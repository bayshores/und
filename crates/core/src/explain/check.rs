//! Validation of Task A answers, shared function/request/stage/key checkers,
//! feature naming/keying, and the shared `explain_runs` lifecycle wrapper.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::Result;
use serde_json::{Map, Value};

use super::recipe::check_recipe;
use super::story::check_story;
use super::{
    clean_text, cut, find_answer, Dropped, ExplainReport, Facts, FeatureBody, NewFeature,
    ProjectStory, Recipe, Refused, ABOUT_LIMIT, QUOTE_LIMIT, STAGE_SUMMARY_LIMIT,
    STAGE_TITLE_LIMIT, SUMMARY_LIMIT,
};
use crate::model::GroupName;
use crate::store::{RunOutcome, Store};

/// The most file summaries and part summaries kept from a unified Task A answer.
const FILE_SUMMARIES_KEPT: usize = 60;
const PART_ABOUT_LIMIT: usize = 200;

/// The most features kept from one answer. The task asks for 2 to 8.
const FEATURES_KEPT: usize = 16;
/// The most functions and requests kept for one feature.
const FUNCTIONS_KEPT: usize = 40;
const REQUESTS_KEPT: usize = 20;
/// The longest name of a feature, in characters and in words.
pub(super) const NAME_LIMIT: usize = 40;
const NAME_WORDS: usize = 5;

/// Starts an `explain_runs` row, executes `body`, records the `RunOutcome`
/// (`Stored`, `Refused`, or `Failed`), and finishes the run.
pub(super) fn with_explain_run<F, U>(
    store: &mut Store,
    agent: &str,
    estimated_tokens: u64,
    used_tokens: U,
    body: F,
) -> Result<ExplainReport>
where
    F: FnOnce(&mut Store, i64) -> Result<ExplainReport>,
    U: FnOnce(&Result<ExplainReport>) -> Option<u64>,
{
    let run = store.start_explain_run(agent, None, estimated_tokens)?;
    let result = body(store, run);
    let outcome = match &result {
        Ok(_) => RunOutcome::Stored,
        Err(error) if error.is::<Refused>() => RunOutcome::Refused,
        Err(_) => RunOutcome::Failed,
    };
    store.finish_explain_run(run, outcome, used_tokens(&result), false)?;
    result
}

/// Checks that an answer JSON object declares `"key": "<expected>"`.
pub(super) fn require_key(
    answer: &Map<String, Value>,
    key: &str,
) -> std::result::Result<(), Refused> {
    match answer.get("key").and_then(Value::as_str).map(str::trim) {
        Some(given) if given == key => Ok(()),
        Some(given) => Err(Refused(format!(
            "it is about the feature \"{}\", not \"{key}\"",
            cut(given, QUOTE_LIMIT)
        ))),
        None => Err(Refused(format!("it does not say \"key\": \"{key}\""))),
    }
}

fn format_drop_reason(prefix: Option<&str>, reason: String) -> String {
    match prefix {
        Some(label) => format!("in {label}: {reason}"),
        None => reason,
    }
}

/// Validates a list of function/class/file references against `facts`,
/// recording counts and drops into `report` and collecting backing files.
pub(super) fn check_functions<F>(
    facts: &Facts,
    list: &[Value],
    prefix: Option<&str>,
    allow: F,
    files: &mut BTreeSet<String>,
    report: &mut ExplainReport,
) -> Vec<String>
where
    F: Fn(&str) -> std::result::Result<(), &'static str>,
{
    let mut functions = Vec::new();
    for item in list {
        report.references += 1;
        let Some(raw) = item.as_str() else {
            report.unknown_references += 1;
            report.dropped.push(Dropped {
                what: cut(&item.to_string(), QUOTE_LIMIT),
                reason: format_drop_reason(prefix, "a function id is text".to_string()),
            });
            continue;
        };
        match facts.function(raw) {
            Ok(id) if functions.contains(&id) => {}
            Ok(id) => {
                if let Err(reason) = allow(&id) {
                    report.dropped.push(Dropped {
                        what: cut(raw, QUOTE_LIMIT),
                        reason: format_drop_reason(prefix, reason.to_string()),
                    });
                } else if functions.len() >= FUNCTIONS_KEPT {
                    report.dropped.push(Dropped {
                        what: cut(raw, QUOTE_LIMIT),
                        reason: format_drop_reason(
                            prefix,
                            format!("at most {FUNCTIONS_KEPT} functions are kept"),
                        ),
                    });
                } else {
                    files.extend(facts.file_of(&id));
                    functions.push(id);
                }
            }
            Err(reason) => {
                report.unknown_references += 1;
                report.dropped.push(Dropped {
                    what: cut(raw, QUOTE_LIMIT),
                    reason: format_drop_reason(prefix, reason),
                });
            }
        }
    }
    functions
}

/// Validates a list of HTTP request references against `facts`, recording
/// counts and drops into `report` and collecting backing files.
pub(super) fn check_requests(
    facts: &Facts,
    list: &[Value],
    prefix: Option<&str>,
    files: &mut BTreeSet<String>,
    report: &mut ExplainReport,
) -> Vec<String> {
    let mut kept_requests = Vec::new();
    for item in list {
        report.references += 1;
        let Some(raw) = item.as_str() else {
            report.unknown_references += 1;
            report.dropped.push(Dropped {
                what: cut(&item.to_string(), QUOTE_LIMIT),
                reason: format_drop_reason(prefix, "a request is text".to_string()),
            });
            continue;
        };
        match facts.request(raw) {
            Ok((request, _)) if kept_requests.contains(&request) => {}
            Ok(_) if kept_requests.len() >= REQUESTS_KEPT => report.dropped.push(Dropped {
                what: cut(raw, QUOTE_LIMIT),
                reason: format_drop_reason(
                    prefix,
                    format!("at most {REQUESTS_KEPT} requests are kept"),
                ),
            }),
            Ok((request, request_files)) => {
                files.extend(request_files.iter().cloned());
                kept_requests.push(request);
            }
            Err(reason) => {
                report.unknown_references += 1;
                report.dropped.push(Dropped {
                    what: cut(raw, QUOTE_LIMIT),
                    reason: format_drop_reason(prefix, reason),
                });
            }
        }
    }
    kept_requests
}

/// Validated fields of one conceptual stage parsed from a JSON entry.
pub(super) struct CheckedStageEntry {
    pub title: String,
    pub summary: String,
    pub functions: Vec<String>,
    /// True when the raw entry listed at least one function id.
    pub had_raw_functions: bool,
}

/// Shared validator for a conceptual stage JSON object used by both Task B
/// (`way::check_stages`) and freeform Q&A (`ask::parse_and_check_ask`).
pub(super) fn check_stage_entry(
    facts: &Facts,
    entry: &Value,
    allow_any_node: bool,
    label: &str,
    mut report: Option<&mut ExplainReport>,
) -> Option<CheckedStageEntry> {
    let Some(obj) = entry.as_object() else {
        if let Some(r) = report.as_deref_mut() {
            r.dropped.push(Dropped {
                what: label.to_string(),
                reason: "it is not an object".to_string(),
            });
        }
        return None;
    };
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(|raw| clean_text(raw, &facts.names))
        .unwrap_or_default();
    let summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .map(|raw| clean_text(raw, &facts.names))
        .unwrap_or_default();
    if title.is_empty() || title.chars().count() > STAGE_TITLE_LIMIT {
        if let Some(r) = report.as_deref_mut() {
            r.dropped.push(Dropped {
                what: label.to_string(),
                reason: format!("its title must have 1 to {STAGE_TITLE_LIMIT} characters"),
            });
        }
        return None;
    }
    if summary.is_empty() || summary.chars().count() > STAGE_SUMMARY_LIMIT {
        if let Some(r) = report.as_deref_mut() {
            r.dropped.push(Dropped {
                what: label.to_string(),
                reason: format!("its summary must have 1 to {STAGE_SUMMARY_LIMIT} characters"),
            });
        }
        return None;
    }

    let mut functions = Vec::new();
    let mut had_raw_functions = false;
    if let Some(list) = obj.get("functions").and_then(Value::as_array) {
        for item in list {
            let Some(raw_fn) = item.as_str() else {
                continue;
            };
            had_raw_functions = true;
            if allow_any_node {
                if let Some(at) = facts.resolve_node(raw_fn) {
                    let id = facts.index.nodes()[at].id.clone();
                    if !functions.contains(&id) {
                        functions.push(id);
                    }
                }
            } else {
                match facts.function(raw_fn) {
                    Ok(id) => {
                        if !functions.contains(&id) {
                            functions.push(id);
                        }
                    }
                    Err(reason) => {
                        if let Some(r) = report.as_deref_mut() {
                            r.dropped.push(Dropped {
                                what: cut(raw_fn, QUOTE_LIMIT),
                                reason: format!("in {label}: {reason}"),
                            });
                        }
                    }
                }
            }
        }
    }

    Some(CheckedStageEntry {
        title,
        summary,
        functions,
        had_raw_functions,
    })
}

/// An answer that passed the checks.
pub(super) struct Checked {
    pub summary: String,
    pub story: Option<ProjectStory>,
    pub features: Vec<NewFeature>,
    pub recipe: Recipe,
    /// Optional verified file summaries (`(path, file_hash, summary)`) returned
    /// by unified Task A so `und explain` also populates file descriptions.
    pub file_summaries: Vec<(String, String, String)>,
    /// Optional verified part descriptions (`("part:<id>", GroupName)`) returned
    /// by unified Task A so `und explain` also populates part summaries.
    pub part_summaries: Vec<(String, GroupName)>,
    pub report: ExplainReport,
}

/// A feature while it is checked.
struct Draft {
    key: String,
    name: String,
    about: String,
    functions: Vec<String>,
    requests: Vec<String>,
    files: BTreeSet<String>,
}

/// Check an answer against the map. `existing` holds the keys of the
/// features stored now. `Err` is the reason the whole answer is refused.
pub(super) fn check_answer(
    text: &str,
    map: &Facts,
    existing: &BTreeSet<String>,
) -> std::result::Result<Checked, String> {
    let answer = find_answer(text, "features")?;
    let mut report = ExplainReport::default();
    let leave_out = |report: &mut ExplainReport, what: String, reason: String| {
        report.dropped.push(Dropped {
            what: cut(&what, QUOTE_LIMIT),
            reason,
        });
    };

    let summary = match answer.get("summary") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(raw)) => {
            let summary = clean_text(raw, &map.names);
            let length = summary.chars().count();
            if length > SUMMARY_LIMIT {
                leave_out(
                    &mut report,
                    "summary".to_string(),
                    format!("it has {length} characters, the limit is {SUMMARY_LIMIT}"),
                );
                String::new()
            } else {
                summary
            }
        }
        Some(_) => {
            leave_out(
                &mut report,
                "summary".to_string(),
                "it is not text".to_string(),
            );
            String::new()
        }
    };

    let Some(Value::Array(entries)) = answer.get("features") else {
        return Err("`features` is not a list".to_string());
    };
    let mut drafts: Vec<Draft> = Vec::new();
    let mut names_used: HashSet<String> = HashSet::new();
    let mut keys_used: HashSet<String> = HashSet::new();
    for (number, entry) in entries.iter().enumerate() {
        let label = match entry.get("name").and_then(Value::as_str) {
            Some(name) => format!("feature \"{}\"", clean_text(name, &map.names)),
            None => format!("feature {}", number + 1),
        };
        let Value::Object(entry) = entry else {
            leave_out(&mut report, label, "it is not an object".to_string());
            continue;
        };

        // Count and check every reference first, so a feature dropped for
        // its words still counts towards "most references point at nothing".
        let mut functions: Vec<String> = Vec::new();
        let mut requests: Vec<String> = Vec::new();
        let mut files: BTreeSet<String> = BTreeSet::new();
        let mut broken: Option<String> = None;
        match entry.get("functions") {
            Some(Value::Array(list)) => {
                functions =
                    check_functions(map, list, Some(&label), |_| Ok(()), &mut files, &mut report);
            }
            None => broken = Some("it lists no functions".to_string()),
            Some(_) => broken = Some("`functions` is not a list".to_string()),
        }
        match entry.get("requests") {
            None | Some(Value::Null) => {}
            Some(Value::Array(list)) => {
                requests = check_requests(map, list, Some(&label), &mut files, &mut report);
            }
            Some(_) => broken = Some("`requests` is not a list".to_string()),
        }
        if let Some(reason) = broken {
            leave_out(&mut report, label, reason);
            continue;
        }

        let name = match entry.get("name") {
            Some(Value::String(raw)) => clean_text(raw, &map.names),
            _ => {
                leave_out(&mut report, label, "it has no name".to_string());
                continue;
            }
        };
        if let Err(reason) = check_name(&name) {
            leave_out(&mut report, label, reason);
            continue;
        }
        let about = match entry.get("about") {
            Some(Value::String(raw)) => clean_text(raw, &map.names),
            _ => String::new(),
        };
        let about_length = about.chars().count();
        if about_length == 0 || about_length > ABOUT_LIMIT {
            leave_out(
                &mut report,
                label,
                format!(
                    "its sentence must have 1 to {ABOUT_LIMIT} characters, it has {about_length}"
                ),
            );
            continue;
        }
        if functions.is_empty() {
            leave_out(
                &mut report,
                label,
                "none of its functions is in the project".to_string(),
            );
            continue;
        }
        if !names_used.insert(name.to_lowercase()) {
            leave_out(
                &mut report,
                label,
                "an earlier feature has the same name".to_string(),
            );
            continue;
        }
        // A key the agent gives back keeps a stored feature's row; any
        // other key is made by und from the name.
        let given = match entry.get("key") {
            Some(Value::String(key)) => Some(key.trim()),
            _ => None,
        };
        let key = match given {
            Some(key) if keys_used.contains(key) => {
                leave_out(
                    &mut report,
                    label,
                    "an earlier feature has the same key".to_string(),
                );
                continue;
            }
            Some(key) if existing.contains(key) => key.to_string(),
            _ => {
                let base = key_from_name(&name);
                let mut key = base.clone();
                let mut number = 2;
                while keys_used.contains(&key) {
                    key = format!("{base}-{number}");
                    number += 1;
                }
                key
            }
        };
        if drafts.len() >= FEATURES_KEPT {
            leave_out(
                &mut report,
                label,
                format!("at most {FEATURES_KEPT} features are kept"),
            );
            continue;
        }
        keys_used.insert(key.clone());
        drafts.push(Draft {
            key,
            name,
            about,
            functions,
            requests,
            files,
        });
    }

    if report.references > 0 && report.unknown_references * 2 > report.references {
        return Err(format!(
            "{} of its {} functions and requests are not in this project; \
             it may be about another project",
            report.unknown_references, report.references
        ));
    }
    if drafts.is_empty() {
        return Err(match report.dropped.last() {
            Some(last) => format!(
                "no feature is left after the checks; the last one dropped: {}: {}",
                last.what, last.reason
            ),
            None => "it lists no features".to_string(),
        });
    }

    let covers: Vec<(&str, &[String], usize)> = drafts
        .iter()
        .map(|d| (d.key.as_str(), d.functions.as_slice(), d.requests.len()))
        .collect();
    let resolve = |raw: &str| map.function(raw).ok();
    let (recipe, recipe_dropped, default_used) =
        check_recipe(answer.get("recipe"), &covers, &resolve);
    report.dropped.extend(recipe_dropped);
    report.default_recipe = default_used;

    let place: HashMap<&str, usize> = recipe
        .order
        .iter()
        .enumerate()
        .map(|(at, key)| (key.as_str(), at))
        .collect();
    let body_for = |draft: Draft| -> std::result::Result<NewFeature, String> {
        let body = FeatureBody {
            functions: draft.functions,
            requests: draft.requests,
            way: Vec::new(),
            notes: Vec::new(),
            stages: Vec::new(),
        };
        let files = draft
            .files
            .into_iter()
            .filter_map(|path| Some((path.clone(), map.hashes?.get(&path)?.clone())))
            .collect();
        Ok(NewFeature {
            place: place[draft.key.as_str()],
            key: draft.key,
            name: draft.name,
            about: draft.about,
            body: serde_json::to_string(&body).map_err(|error| error.to_string())?,
            files,
        })
    };
    let mut features: Vec<NewFeature> = Vec::new();
    for draft in drafts {
        features.push(body_for(draft)?);
    }
    features.sort_by_key(|feature| feature.place);
    report.stored = features.iter().map(|f| f.key.clone()).collect();
    let kept_keys: HashSet<&str> = features.iter().map(|f| f.key.as_str()).collect();
    let story = check_story(answer.get("story"), &summary, map, &kept_keys, &mut report);
    let file_summaries = check_file_summaries(
        answer
            .get("file_summaries")
            .or_else(|| answer.get("summaries")),
        map,
        &mut report,
    );
    let part_summaries = check_part_summaries(
        answer
            .get("part_summaries")
            .or_else(|| answer.get("parts")),
        map,
        &mut report,
    );
    Ok(Checked {
        summary,
        story,
        features,
        recipe,
        file_summaries,
        part_summaries,
        report,
    })
}

/// Validates optional `file_summaries` from a unified Task A answer against
/// exact scanned file hashes. Unknown paths or invalid text are dropped cleanly.
fn check_file_summaries(
    value: Option<&Value>,
    map: &Facts,
    report: &mut ExplainReport,
) -> Vec<(String, String, String)> {
    let Some(hashes) = map.hashes else {
        return Vec::new();
    };
    let entries = match value {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(list)) => list.as_slice(),
        Some(_) => {
            report.dropped.push(Dropped {
                what: "file_summaries".to_string(),
                reason: "it is not a list".to_string(),
            });
            return Vec::new();
        }
    };
    let mut kept = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (idx, entry) in entries.iter().enumerate() {
        let label = format!("file summary {}", idx + 1);
        let Some(obj) = entry.as_object() else {
            report.dropped.push(Dropped {
                what: label,
                reason: "it is not an object".to_string(),
            });
            continue;
        };
        let Some(raw_path) = obj.get("path").and_then(Value::as_str) else {
            report.dropped.push(Dropped {
                what: label,
                reason: "it names no file path".to_string(),
            });
            continue;
        };
        let path = raw_path.trim().trim_start_matches("./").to_string();
        let Some(hash) = hashes.get(&path) else {
            report.dropped.push(Dropped {
                what: cut(&path, QUOTE_LIMIT),
                reason: "no source file of the project has this path".to_string(),
            });
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let Some(raw_summary) = obj.get("summary").and_then(Value::as_str) else {
            report.dropped.push(Dropped {
                what: cut(&path, QUOTE_LIMIT),
                reason: "its description is missing".to_string(),
            });
            continue;
        };
        let summary = clean_text(raw_summary, &map.names);
        let len = summary.chars().count();
        if len == 0 || len > SUMMARY_LIMIT {
            report.dropped.push(Dropped {
                what: cut(&path, QUOTE_LIMIT),
                reason: format!("its description must have 1 to {SUMMARY_LIMIT} characters"),
            });
            continue;
        }
        if kept.len() >= FILE_SUMMARIES_KEPT {
            break;
        }
        kept.push((path, hash.clone(), summary));
    }
    kept
}

/// Validates optional `part_summaries` from a unified Task A answer against the
/// graph's detected parts, keyed as `part:<id>` for `Store::save_group_names`.
fn check_part_summaries(
    value: Option<&Value>,
    map: &Facts,
    report: &mut ExplainReport,
) -> Vec<(String, GroupName)> {
    let entries = match value {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(list)) => list.as_slice(),
        Some(_) => {
            report.dropped.push(Dropped {
                what: "part_summaries".to_string(),
                reason: "it is not a list".to_string(),
            });
            return Vec::new();
        }
    };
    let mut kept = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (idx, entry) in entries.iter().enumerate() {
        let label = format!("part summary {}", idx + 1);
        let Some(obj) = entry.as_object() else {
            report.dropped.push(Dropped {
                what: label,
                reason: "it is not an object".to_string(),
            });
            continue;
        };
        let raw_id = obj
            .get("id")
            .or_else(|| obj.get("key"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if raw_id.is_empty() {
            report.dropped.push(Dropped {
                what: label,
                reason: "it names no part id".to_string(),
            });
            continue;
        }
        let lookup = raw_id.strip_prefix("part:").unwrap_or(raw_id);
        let Some(part) = map.index.parts().iter().find(|p| {
            p.id.eq_ignore_ascii_case(lookup)
                || p.name.eq_ignore_ascii_case(lookup)
                || p.folder.trim_end_matches('/').eq_ignore_ascii_case(lookup)
        }) else {
            report.dropped.push(Dropped {
                what: cut(raw_id, QUOTE_LIMIT),
                reason: "no part of the project has this id or name".to_string(),
            });
            continue;
        };
        let key = format!("part:{}", part.id);
        if !seen.insert(key.clone()) {
            continue;
        }
        let name = match obj.get("name").and_then(Value::as_str) {
            Some(raw) => {
                let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                if check_name(&cleaned).is_ok() {
                    cleaned
                } else {
                    part.name.clone()
                }
            }
            None => part.name.clone(),
        };
        let about = obj
            .get("about")
            .or_else(|| obj.get("summary"))
            .and_then(Value::as_str)
            .map(|raw| clean_text(raw, &map.names))
            .filter(|text| !text.is_empty() && text.chars().count() <= PART_ABOUT_LIMIT);
        if about.is_none() && name == part.name {
            continue;
        }
        kept.push((key, GroupName { name, about }));
    }
    kept
}

/// Why a feature's name cannot be stored, if it cannot.
pub(crate) fn check_name(name: &str) -> std::result::Result<(), String> {
    if name.is_empty() {
        return Err("its name is empty".to_string());
    }
    if name.chars().count() > NAME_LIMIT || name.split(' ').count() > NAME_WORDS {
        return Err(format!(
            "its name is too long. a name has at most {NAME_WORDS} words and {NAME_LIMIT} characters"
        ));
    }
    if name.contains(['.', '/', '#']) {
        return Err(
            "its name looks like a file or function; a name says what a person does".to_string(),
        );
    }
    Ok(())
}

/// A feature's key, made from its name: small letters, spaces to `-`,
/// other signs left out. "Uploading a video!" is `uploading-a-video`.
pub fn key_from_name(name: &str) -> String {
    let mut key = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            key.push(c);
        } else if (c.is_whitespace() || c == '-' || c == '_')
            && !key.is_empty()
            && !key.ends_with('-')
        {
            key.push('-');
        }
    }
    let key = key.trim_end_matches('-').to_string();
    if key.is_empty() {
        "feature".to_string()
    } else {
        key
    }
}
