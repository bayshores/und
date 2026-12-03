//! The answer to task B, the way through one feature, checked against the
//! map and stored inside the feature.

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde_json::Value;

use super::{
    clean_text, cut, find_answer, Dropped, ExplainReport, Facts, Note, NoteKind, Refused, Stop,
    QUOTE_LIMIT,
};
use crate::model::NodeKind;
use crate::requests::requests_in_store;
use crate::store::{RunOutcome, Store};
use crate::view::GraphIndex;

/// The most stops and notes kept for one feature, and the fewest stops a
/// way needs.
const STOPS_KEPT: usize = 12;
const STOPS_NEEDED: usize = 2;
const NOTES_KEPT: usize = 3;
/// The longest sentence of a stop or a note, in characters.
const STOP_TEXT_LIMIT: usize = 240;

/// Check the answer to task B for the feature `key` and store its way and
/// notes inside the feature, as a run of its own (`explain_runs`). Bad
/// stops and notes are dropped with a reason; a way left with fewer than
/// 2 stops is dropped and the feature stays without one. An answer about
/// another feature, or with no JSON, is refused (`Refused`).
pub fn apply_way(store: &mut Store, key: &str, text: &str) -> Result<ExplainReport> {
    let agent = store
        .features()?
        .into_iter()
        .find(|f| f.key == key)
        .map(|f| f.agent)
        .unwrap_or_default();
    let run = store.start_explain_run(&agent, None, 0)?;
    let result = apply_way_in_run(store, key, text, run);
    let outcome = match &result {
        Ok(_) => RunOutcome::Stored,
        Err(error) if error.is::<Refused>() => RunOutcome::Refused,
        Err(_) => RunOutcome::Failed,
    };
    store.finish_explain_run(run, outcome, None, false)?;
    result
}

/// `apply_way` for a run the caller started and finishes itself.
pub fn apply_way_in_run(
    store: &mut Store,
    key: &str,
    text: &str,
    run: i64,
) -> Result<ExplainReport> {
    let Some(feature) = store.features()?.into_iter().find(|f| f.key == key) else {
        bail!("there is no feature with the key {key}");
    };
    let index = GraphIndex::new(store.load_graph()?);
    let requests = requests_in_store(&index, store)?;
    let hashes = store.file_hashes()?;
    let facts = Facts::new(&index, &requests, &hashes);

    let answer = find_answer(text, "way").map_err(Refused)?;
    match answer.get("key").and_then(Value::as_str).map(str::trim) {
        Some(given) if given == key => {}
        Some(given) => {
            return Err(Refused(format!(
                "it is about the feature \"{}\", not \"{key}\"",
                cut(given, QUOTE_LIMIT)
            ))
            .into())
        }
        None => return Err(Refused(format!("it does not say \"key\": \"{key}\"")).into()),
    }
    let Some(Value::Array(stops)) = answer.get("way") else {
        return Err(Refused("`way` is not a list".to_string()).into());
    };

    let mut report = ExplainReport {
        run,
        ..ExplainReport::default()
    };
    let checked = check_way(&facts, stops, answer.get("notes"), &mut report);
    let files: Vec<(String, String)> = checked
        .files
        .into_iter()
        .filter_map(|path| Some((path.clone(), hashes.get(&path)?.clone())))
        .collect();

    let mut body = feature.body;
    body.way = checked.way;
    body.notes = checked.notes;
    store.save_way(key, &serde_json::to_string(&body)?, &files)?;
    report.stored = vec![key.to_string()];
    Ok(report)
}

/// A way and notes that passed the checks, with the files they point at.
pub(super) struct CheckedWay {
    pub way: Vec<Stop>,
    pub notes: Vec<Note>,
    pub files: BTreeSet<String>,
}

/// Check the stops of a way and its notes (`None` or `null` for none).
/// Bad ones are dropped into `report` with a reason; a way left with
/// fewer than 2 stops is dropped as a whole.
pub(super) fn check_way(
    facts: &Facts,
    stops: &[Value],
    notes_value: Option<&Value>,
    report: &mut ExplainReport,
) -> CheckedWay {
    let mut files: BTreeSet<String> = BTreeSet::new();
    let mut way: Vec<Stop> = Vec::new();
    for (number, entry) in stops.iter().enumerate() {
        let label = format!("stop {}", number + 1);
        report.references += 1;
        match check_point(facts, entry) {
            Ok(_) if way.len() >= STOPS_KEPT => report.dropped.push(Dropped {
                what: label,
                reason: format!("at most {STOPS_KEPT} stops are kept"),
            }),
            Ok((at, line, text, file)) => {
                files.insert(file);
                way.push(Stop { at, line, text });
            }
            Err((reason, unknown)) => {
                report.unknown_references += usize::from(unknown);
                report.dropped.push(Dropped {
                    what: label,
                    reason,
                });
            }
        }
    }
    if way.len() < STOPS_NEEDED {
        if !way.is_empty() || !stops.is_empty() {
            report.dropped.push(Dropped {
                what: "way".to_string(),
                reason: format!(
                    "a way needs at least {STOPS_NEEDED} good stops, it has {}",
                    way.len()
                ),
            });
        }
        way.clear();
    }

    let mut notes: Vec<Note> = Vec::new();
    let raw_notes = match notes_value {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(notes)) => notes.as_slice(),
        Some(_) => {
            report.dropped.push(Dropped {
                what: "notes".to_string(),
                reason: "it is not a list".to_string(),
            });
            &[][..]
        }
    };
    for (number, entry) in raw_notes.iter().enumerate() {
        let label = format!("note {}", number + 1);
        report.references += 1;
        let kind = match entry.get("kind").and_then(Value::as_str).map(str::trim) {
            Some("warning") => Ok(NoteKind::Warning),
            Some("fact") => Ok(NoteKind::Fact),
            _ => Err("its kind is \"warning\" or \"fact\"".to_string()),
        };
        match (check_point(facts, entry), kind) {
            (Ok(_), Ok(_)) if notes.len() >= NOTES_KEPT => report.dropped.push(Dropped {
                what: label,
                reason: format!("at most {NOTES_KEPT} notes are kept"),
            }),
            (Ok((at, line, text, file)), Ok(kind)) => {
                files.insert(file);
                notes.push(Note {
                    at,
                    line,
                    kind,
                    text,
                });
            }
            (Err((reason, unknown)), _) => {
                report.unknown_references += usize::from(unknown);
                report.dropped.push(Dropped {
                    what: label,
                    reason,
                });
            }
            (_, Err(reason)) => report.dropped.push(Dropped {
                what: label,
                reason,
            }),
        }
    }

    // Only the files of what was kept are tied to the feature.
    let kept: BTreeSet<String> = way
        .iter()
        .map(|stop| &stop.at)
        .chain(notes.iter().map(|note| &note.at))
        .filter_map(|id| facts.file_of(id))
        .collect();
    files.retain(|file| kept.contains(file));
    CheckedWay { way, notes, files }
}

/// A stop or a note's place and text: (function id, line, text, file),
/// or why it is dropped and whether it points at nothing in the map.
fn check_point(
    facts: &Facts,
    entry: &Value,
) -> Result<(String, u32, String, String), (String, bool)> {
    let Value::Object(entry) = entry else {
        return Err(("it is not an object".to_string(), true));
    };
    let Some(raw) = entry.get("at").and_then(Value::as_str) else {
        return Err(("it names no function in \"at\"".to_string(), true));
    };
    let id = facts
        .function(raw)
        .map_err(|reason| (format!("{}: {reason}", cut(raw, QUOTE_LIMIT)), true))?;
    let index = facts.index;
    let node = &index.nodes()[index.node_index(&id).expect("a checked id is in the map")];
    if !matches!(node.kind, NodeKind::Function | NodeKind::Class) {
        return Err((format!("{id} is a file; a stop is at a function"), true));
    }
    let (Some(start), Some(end)) = (node.start_line, node.end_line) else {
        return Err((format!("{id} has no lines"), true));
    };
    let line = match entry.get("line").and_then(Value::as_u64) {
        Some(line) if (u64::from(start)..=u64::from(end)).contains(&line) => line as u32,
        Some(line) => {
            return Err((
                format!("line {line} is outside {id}, which has lines {start}-{end}"),
                true,
            ))
        }
        None => return Err(("its line is not a whole number".to_string(), true)),
    };
    let text = match entry.get("text").and_then(Value::as_str) {
        Some(raw) => clean_text(raw, &facts.names),
        None => String::new(),
    };
    let length = text.chars().count();
    if length == 0 || length > STOP_TEXT_LIMIT {
        return Err((
            format!("its sentence must have 1 to {STOP_TEXT_LIMIT} characters, it has {length}"),
            false,
        ));
    }
    let file = facts.file_of(&id).unwrap_or_default();
    Ok((id, line, text, file))
}
