//! The answer to task B, the way through one feature, checked against the
//! map and stored inside the feature.

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde_json::Value;

use super::{
    check_stage_entry, clean_text, cut, find_answer, require_key, with_explain_run, Dropped,
    ExplainReport, Facts, FeatureStage, Note, NoteKind, Refused, Stop, QUOTE_LIMIT, STAGES_KEPT,
};
use crate::model::NodeKind;
use crate::requests::requests_in_store;
use crate::store::Store;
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
    with_explain_run(
        store,
        &agent,
        0,
        |_| None,
        |store, run| apply_way_in_run(store, key, text, run),
    )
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
    require_key(&answer, key)?;
    let Some(Value::Array(stops)) = answer.get("way") else {
        return Err(Refused("`way` is not a list".to_string()).into());
    };

    let mut report = ExplainReport {
        run,
        ..ExplainReport::default()
    };
    let checked = check_way(
        &facts,
        stops,
        answer.get("notes"),
        answer.get("stages"),
        &mut report,
    );
    let files: Vec<(String, String)> = checked
        .files
        .into_iter()
        .filter_map(|path| Some((path.clone(), hashes.get(&path)?.clone())))
        .collect();

    let mut body = feature.body;
    body.way = checked.way;
    body.notes = checked.notes;
    body.stages = checked.stages;
    store.save_way(key, &serde_json::to_string(&body)?, &files)?;
    report.stored = vec![key.to_string()];
    Ok(report)
}

/// Checks and stores a batched Task B answer covering `keys` in one agent call.
///
/// Accepts `{"ways": [{"key": "...", "way": [...], "stages": [...], "notes": [...]}, ...]}`
/// (or a single-feature `{"key": "...", "way": [...]}` fallback) and validates
/// every feature through `check_way` with the exact same line/function checks.
/// Returns one `(key, Ok(report) | Err(reason))` result per requested key.
pub fn apply_ways_batch_in_run(
    store: &mut Store,
    keys: &[String],
    text: &str,
    run: i64,
) -> Result<Vec<(String, std::result::Result<ExplainReport, String>)>> {
    let entries: Vec<serde_json::Map<String, Value>> = match find_answer(text, "ways") {
        Ok(object) => match object.get("ways").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(|v| v.as_object().cloned()).collect(),
            None => {
                return Ok(keys
                    .iter()
                    .map(|k| (k.clone(), Err("`ways` is not a list".to_string())))
                    .collect());
            }
        },
        Err(batch_err) => match find_answer(text, "way") {
            Ok(single) => vec![single],
            Err(_) => {
                return Ok(keys
                    .iter()
                    .map(|k| {
                        (
                            k.clone(),
                            Err(format!("the answer was refused: {batch_err}")),
                        )
                    })
                    .collect());
            }
        },
    };

    let stored_features = store.features()?;
    let index = GraphIndex::new(store.load_graph()?);
    let requests = requests_in_store(&index, store)?;
    let hashes = store.file_hashes()?;
    let facts = Facts::new(&index, &requests, &hashes);

    let mut results = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(feature) = stored_features.iter().find(|f| &f.key == key) else {
            results.push((
                key.clone(),
                Err(format!("there is no feature with the key {key}")),
            ));
            continue;
        };
        let Some(entry) = entries.iter().find(|obj| {
            obj.get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|given| given == key)
        }) else {
            results.push((
                key.clone(),
                Err("the batch answer left this feature out".to_string()),
            ));
            continue;
        };
        let Some(Value::Array(stops)) = entry.get("way") else {
            results.push((key.clone(), Err("`way` is not a list".to_string())));
            continue;
        };
        let mut report = ExplainReport {
            run,
            ..ExplainReport::default()
        };
        let checked = check_way(
            &facts,
            stops,
            entry.get("notes"),
            entry.get("stages"),
            &mut report,
        );
        if checked.way.is_empty() {
            results.push((
                key.clone(),
                Err("its way had fewer than 2 good stops".to_string()),
            ));
            continue;
        }
        let files: Vec<(String, String)> = checked
            .files
            .into_iter()
            .filter_map(|path| Some((path.clone(), hashes.get(&path)?.clone())))
            .collect();
        let mut body = feature.body.clone();
        body.way = checked.way;
        body.notes = checked.notes;
        body.stages = checked.stages;
        store.save_way(key, &serde_json::to_string(&body)?, &files)?;
        report.stored = vec![key.clone()];
        results.push((key.clone(), Ok(report)));
    }
    Ok(results)
}

/// A way, conceptual stages, and notes that passed the checks, with the files they point at.
pub(super) struct CheckedWay {
    pub way: Vec<Stop>,
    pub notes: Vec<Note>,
    pub stages: Vec<FeatureStage>,
    pub files: BTreeSet<String>,
}

/// Check the stops of a way, its optional conceptual stages, and its notes
/// (`None` or `null` for none). Bad ones are dropped into `report` with a reason;
/// a way left with fewer than 2 stops is dropped as a whole.
pub(super) fn check_way(
    facts: &Facts,
    stops: &[Value],
    notes_value: Option<&Value>,
    stages_value: Option<&Value>,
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

    let stages = check_stages(facts, stages_value, &way, &mut files, report);

    // Only the files of what was kept are tied to the feature.
    let kept: BTreeSet<String> = way
        .iter()
        .map(|stop| &stop.at)
        .chain(notes.iter().map(|note| &note.at))
        .chain(stages.iter().flat_map(|stage| stage.functions.iter()))
        .filter_map(|id| facts.file_of(id))
        .collect();
    files.retain(|file| kept.contains(file));
    CheckedWay {
        way,
        notes,
        stages,
        files,
    }
}

/// Validates optional conceptual `stages` returned alongside `way`.
/// Invalid function references are dropped individually; if `stop_range` is
/// omitted or invalid, it is inferred from matching stops in `way`.
fn check_stages(
    facts: &Facts,
    stages_value: Option<&Value>,
    way: &[Stop],
    files: &mut BTreeSet<String>,
    report: &mut ExplainReport,
) -> Vec<FeatureStage> {
    let raw_stages = match stages_value {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(list)) => list.as_slice(),
        Some(_) => {
            report.dropped.push(Dropped {
                what: "stages".to_string(),
                reason: "it is not a list".to_string(),
            });
            return Vec::new();
        }
    };

    let mut stages = Vec::new();
    for (idx, entry) in raw_stages.iter().enumerate() {
        let label = format!("stage {}", idx + 1);
        if stages.len() >= STAGES_KEPT {
            report.dropped.push(Dropped {
                what: label,
                reason: format!("at most {STAGES_KEPT} stages are kept"),
            });
            continue;
        }
        let Some(parsed) = check_stage_entry(facts, entry, false, &label, Some(&mut *report))
        else {
            continue;
        };
        let mut functions = parsed.functions;
        for id in &functions {
            if let Some(file) = facts.file_of(id) {
                files.insert(file);
            }
        }

        let parsed_range = entry
            .as_object()
            .and_then(|obj| obj.get("stop_range"))
            .and_then(Value::as_array)
            .and_then(|arr| {
                if arr.len() == 2 {
                    let start = arr[0].as_u64()? as usize;
                    let end = arr[1].as_u64()? as usize;
                    let max_len = way.len();
                    let clamped_start = start.min(max_len);
                    let clamped_end = end.clamp(clamped_start, max_len);
                    Some((clamped_start, clamped_end))
                } else {
                    None
                }
            });

        let stop_range = parsed_range.unwrap_or_else(|| {
            if way.is_empty() || functions.is_empty() {
                (0, 0)
            } else {
                let first = way.iter().position(|stop| functions.contains(&stop.at));
                let last = way.iter().rposition(|stop| functions.contains(&stop.at));
                match (first, last) {
                    (Some(s), Some(e)) => (s, e + 1),
                    _ => (0, 0),
                }
            }
        });

        // Fill in functions from the stop_range if the agent only gave stop_range.
        if functions.is_empty() && stop_range.0 < stop_range.1 && stop_range.1 <= way.len() {
            for stop in &way[stop_range.0..stop_range.1] {
                if !functions.contains(&stop.at) {
                    if let Some(file) = facts.file_of(&stop.at) {
                        files.insert(file);
                    }
                    functions.push(stop.at.clone());
                }
            }
        }

        stages.push(FeatureStage {
            title: parsed.title,
            summary: parsed.summary,
            functions,
            stop_range,
        });
    }
    stages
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
