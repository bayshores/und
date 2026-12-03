//! "Lights on": which features and functions the person has understood.
//!
//! A feature is lit when the person walked it and then said, in their own
//! words, what it does (`Understood::explain`, at least 4 words). Nobody
//! checks the sentence, not und and not an agent: lighting is the person's
//! own act.
//!
//! Lights are per function. When the person explained a feature, und kept
//! the hash of each function's own lines (`GraphIndex::body_hash`). A
//! function whose hash is different now goes dim, with the reason
//! "changed since you understood it". When the trail of the agent shows
//! that an agent wrote the function's file after the explanation, the
//! reason names the agent. A function with no hash, then or now (a map
//! from an older und, or a class or a file), never counts as changed.
//!
//! The sentence is the person's own data. It is read from `.und` through
//! `Understood`, and goes into the paragraph (`say_out_loud`) that the
//! person reads and copies. It is never put into a task for an agent and
//! never into `und pack`; nothing in `explain` or `pack` reads it.

use std::collections::{BTreeMap, BTreeSet};

use crate::catchup::{clean_sentence, Understood};
use crate::explain::{strip_controls, Explained, Feature};
use crate::layout_features::lists_request;
use crate::parts::PartKind;
use crate::requests::{RequestStatus, Requests};
use crate::trail::{TrailEvent, TrailKind};
use crate::view::GraphIndex;
use crate::voice::Voice;

/// Seconds that one stop of a feature's way takes to walk.
const SECONDS_PER_STOP: usize = 15;
/// The most names the paragraph lists as not lit before it says
/// "and 2 more".
const NAMED: usize = 3;
/// The longest agent name that is shown.
const AGENT_CHARS: usize = 40;

/// How a piece of the paragraph is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Plain,
    /// The name of a kind of program ("web app", "server"), in the color
    /// of that kind.
    Part(PartKind),
    /// A name of code or of a product ("React").
    Code,
    /// The person's own words about a lit feature.
    Lit,
    /// The end about the features that are not lit yet, in the dim color.
    Dim,
}

/// A piece of a text with how it is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub mark: Mark,
}

impl Piece {
    pub fn new(text: impl Into<String>, mark: Mark) -> Piece {
        Piece {
            text: text.into(),
            mark,
        }
    }

    pub fn plain(text: impl Into<String>) -> Piece {
        Piece::new(text, Mark::Plain)
    }
}

/// Why a function is dim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Its lines changed since the person understood it.
    Changed,
    /// The same, and the trail shows that this agent wrote its file after
    /// the person understood it.
    ChangedByAgent(String),
}

impl Why {
    /// The note for the picture.
    pub fn words(&self) -> String {
        match self {
            Why::Changed => "changed since you understood it".to_string(),
            Why::ChangedByAgent(agent) => {
                format!("{agent} changed this since you understood it")
            }
        }
    }
}

/// A function that was lit and went dim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DimFunction {
    /// Its id in the map.
    pub id: String,
    /// The key of the feature the person explained it in.
    pub feature: String,
    pub why: Why,
}

/// A request of the web app, drawn as a bridge, that is lit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LitBridge {
    /// The route's method, or the request's when the route does not say.
    pub method: Option<String>,
    /// The address as the route writes it: `/scans/*/video`.
    pub path: String,
    /// The id of the function that sends it (its file when it is sent from
    /// outside any function).
    pub from: String,
    /// The id of the function that answers it, or of its file.
    pub to: String,
}

/// The feature to light next, and how long walking it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Next {
    pub key: String,
    /// 15 seconds per stop of its way, in whole minutes, at least 1.
    pub minutes: u32,
}

/// What is lit, worked out from what the person explained.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lights {
    /// Ids of the functions (or classes or files) that are lit, each once,
    /// in the order of the features.
    pub lit_functions: Vec<String>,
    /// The functions that were lit and are dim now.
    pub dim_functions: Vec<DimFunction>,
    /// The linked requests of lit features whose two ends are not dim.
    pub lit_bridges: Vec<LitBridge>,
    /// The keys of the lit features, in the order of the recipe.
    pub lit_features: Vec<String>,
    /// The feature the person walks next: the lead when it is not lit,
    /// else the first one that is not, in the order of the recipe. `None`
    /// when every shown feature is lit.
    pub next: Option<Next>,
}

/// The ids a feature points at: its functions and the places of its way,
/// each once, in order.
fn ids_of(feature: &Feature) -> Vec<&str> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    feature
        .body
        .functions
        .iter()
        .map(String::as_str)
        .chain(feature.body.way.iter().map(|stop| stop.at.as_str()))
        .filter(|id| seen.insert(id))
        .collect()
}

/// The hash of each function of `feature` as the map has it now, to give
/// to `Understood::explain`. A function with no hash is not in it.
pub fn hashes_of(index: &GraphIndex, feature: &Feature) -> BTreeMap<String, String> {
    ids_of(feature)
        .into_iter()
        .filter_map(|id| {
            let hash = index.body_hash(index.node_index(id)?)?;
            Some((id.to_string(), hash.to_string()))
        })
        .collect()
}

/// The shown features in the order of the recipe.
fn in_recipe_order(explained: &Explained) -> Vec<&Feature> {
    let mut features: Vec<&Feature> = Vec::new();
    for key in &explained.recipe.order {
        if let Some(feature) = explained.features.iter().find(|f| &f.key == key) {
            if !features.iter().any(|seen| seen.key == feature.key) {
                features.push(feature);
            }
        }
    }
    for feature in &explained.features {
        if !features.iter().any(|seen| seen.key == feature.key) {
            features.push(feature);
        }
    }
    features
}

/// How an agent is named for the person: "claude-code" is "Claude Code".
fn agent_words(raw: &str) -> String {
    let name = strip_controls(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match name.to_lowercase().as_str() {
        "claude-code" | "claude" => "Claude Code".to_string(),
        "codex" => "Codex".to_string(),
        _ => name.chars().take(AGENT_CHARS).collect(),
    }
}

/// Minutes to walk a feature of `stops` stops: 15 seconds a stop, rounded
/// to whole minutes (half a minute rounds up), at least 1.
pub fn minutes_for(stops: usize) -> u32 {
    let seconds = stops.saturating_mul(SECONDS_PER_STOP);
    u32::try_from(seconds.saturating_add(30) / 60)
        .unwrap_or(u32::MAX)
        .max(1)
}

/// What is lit, for the features in `explained` (hidden and gone ones are
/// not in it, so they are never lit), what the person said in
/// `understood`, and the edits of agents in `trail` (only events of kind
/// edit count; `Trail::edits_since` gives them). `requests` are the
/// project's requests, for the bridges.
pub fn lights(
    index: &GraphIndex,
    requests: &Requests,
    explained: &Explained,
    understood: &Understood,
    trail: &[TrailEvent],
) -> Lights {
    let features = in_recipe_order(explained);
    let mut lights = Lights::default();
    let mut lit: Vec<(&Feature, i64)> = Vec::new();
    for feature in &features {
        if let Some(said) = understood.explanations.get(&feature.key) {
            lights.lit_features.push(feature.key.clone());
            lit.push((feature, said.at_ms));
        }
    }

    // A function is dim when its hash differs in any feature that lit it.
    let mut dim: BTreeMap<String, DimFunction> = BTreeMap::new();
    let mut lit_ids: Vec<String> = Vec::new();
    for &(feature, at_ms) in &lit {
        let said = &understood.explanations[&feature.key];
        for id in ids_of(feature) {
            let Some(node) = index.node_index(id) else {
                continue;
            };
            let changed = match (said.hashes.get(id), index.body_hash(node)) {
                (Some(then), Some(now)) => then != now,
                // Unknown then or now: never changed.
                _ => false,
            };
            if changed {
                dim.entry(id.to_string()).or_insert_with(|| {
                    let path = index.nodes()[node].path.as_deref();
                    let agent = trail
                        .iter()
                        .rev()
                        .find(|event| {
                            event.kind == TrailKind::Edit
                                && event.at_ms > at_ms
                                && path.is_some()
                                && event.path.as_deref() == path
                        })
                        .map(|event| agent_words(&event.agent))
                        .filter(|agent| !agent.is_empty());
                    DimFunction {
                        id: id.to_string(),
                        feature: feature.key.clone(),
                        why: match agent {
                            Some(agent) => Why::ChangedByAgent(agent),
                            None => Why::Changed,
                        },
                    }
                });
            } else if !lit_ids.iter().any(|seen| seen == id) {
                lit_ids.push(id.to_string());
            }
        }
    }
    lit_ids.retain(|id| !dim.contains_key(id));
    lights.lit_functions = lit_ids;
    lights.dim_functions = dim.into_values().collect();
    // In the order of the features, not of the ids.
    let place = |id: &str| {
        lit.iter()
            .position(|(feature, _)| feature.key == id)
            .unwrap_or(usize::MAX)
    };
    lights
        .dim_functions
        .sort_by_key(|function| (place(&function.feature), function.id.clone()));

    // Bridges: a linked request that a lit feature lists, with two ends
    // that are not dim.
    let is_dim = |id: &str| lights.dim_functions.iter().any(|dim| dim.id == id);
    let mut bridges: Vec<LitBridge> = Vec::new();
    for request in &requests.requests {
        let (RequestStatus::Linked, Some(route)) = (request.status, request.route.as_ref()) else {
            continue;
        };
        let method = route.method.as_deref().or(request.method.as_deref());
        if !lit
            .iter()
            .any(|(feature, _)| lists_request(feature, method, &route.path))
        {
            continue;
        }
        let id_of = |place: &crate::requests::CodePlace| {
            index.nodes()[place.function.unwrap_or(place.file)]
                .id
                .clone()
        };
        let bridge = LitBridge {
            method: method.map(str::to_string),
            path: route.path.clone(),
            from: id_of(&request.from),
            to: id_of(&route.place),
        };
        if !is_dim(&bridge.from) && !is_dim(&bridge.to) && !bridges.contains(&bridge) {
            bridges.push(bridge);
        }
    }
    lights.lit_bridges = bridges;

    // The next feature to light: the lead first.
    let not_lit = |feature: &Feature| !lights.lit_features.contains(&feature.key);
    let next = features
        .iter()
        .find(|feature| feature.key == explained.recipe.lead && not_lit(feature))
        .or_else(|| features.iter().find(|feature| not_lit(feature)));
    lights.next = next.map(|feature| Next {
        key: feature.key.clone(),
        minutes: minutes_for(feature.body.way.len()),
    });
    lights
}

/// The paragraph the person can say out loud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    pub pieces: Vec<Piece>,
}

impl Paragraph {
    /// The paragraph as plain text, to copy.
    pub fn text(&self) -> String {
        self.pieces
            .iter()
            .map(|piece| piece.text.as_str())
            .collect()
    }
}

/// "uploading a video" as a name inside a sentence: the first letter is
/// lowercase unless the first word has a capital inside it (an acronym or
/// a code name).
fn lower_start(name: &str) -> String {
    let first_word = name.split(' ').next().unwrap_or("");
    if first_word.chars().skip(1).any(char::is_uppercase) {
        return name.to_string();
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "a isn't lit yet", "a and b aren't lit yet", "a, b, c and 2 more aren't
/// lit yet".
fn not_lit_words(names: &[String]) -> String {
    let (shown, more) = if names.len() > NAMED + 1 {
        (&names[..NAMED], names.len() - NAMED)
    } else {
        (names, 0)
    };
    let mut list = match shown {
        [one] => one.clone(),
        [first @ .., last] if more == 0 => format!("{} and {last}", first.join(", ")),
        _ => shown.join(", "),
    };
    if more > 0 {
        list = format!("{list} and {more} more");
    }
    let verb = if names.len() == 1 { "isn't" } else { "aren't" };
    format!("{list} {verb} lit yet")
}

/// The paragraph the person can say out loud: und's exact sentence about
/// the kind of project, then the person's own sentence for each lit
/// feature in the order of the recipe, then, dim, the features that are
/// not lit yet. Each sentence but the last ends with a period, unless the
/// person ended theirs with a sign. The person's words are cleaned of
/// control signs and nothing else. `lights` is `lights(...)` for the same
/// `explained` and `understood`.
pub fn say_out_loud(
    index: &GraphIndex,
    explained: &Explained,
    lights: &Lights,
    understood: &Understood,
) -> Paragraph {
    // Each sentence as pieces.
    let mut sentences: Vec<Vec<Piece>> = vec![index.summary_pieces(Voice::Spoken)];
    for key in &lights.lit_features {
        let Some(said) = understood.explanations.get(key) else {
            continue;
        };
        let sentence = clean_sentence(&said.sentence);
        if !sentence.is_empty() {
            sentences.push(vec![Piece::new(sentence, Mark::Lit)]);
        }
    }
    let names: Vec<String> = in_recipe_order(explained)
        .into_iter()
        .filter(|feature| !lights.lit_features.contains(&feature.key))
        .map(|feature| lower_start(&clean_sentence(&feature.name)))
        .filter(|name| !name.is_empty())
        .collect();
    if !names.is_empty() {
        sentences.push(vec![Piece::new(not_lit_words(&names), Mark::Dim)]);
    }

    let mut pieces: Vec<Piece> = Vec::new();
    let last = sentences.len() - 1;
    for (number, sentence) in sentences.into_iter().enumerate() {
        let ends_with_sign = sentence
            .last()
            .is_some_and(|piece| piece.text.ends_with(['.', '!', '?']));
        pieces.extend(sentence);
        if number != last {
            pieces.push(Piece::plain(if ends_with_sign { " " } else { ". " }));
        }
    }
    Paragraph { pieces }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_takes_fifteen_seconds_a_stop_in_whole_minutes() {
        // No stops, or a short way: still a minute.
        assert_eq!(minutes_for(0), 1);
        assert_eq!(minutes_for(1), 1);
        assert_eq!(minutes_for(2), 1);
        assert_eq!(minutes_for(3), 1);
        // 6 stops are 90 seconds: half a minute rounds up.
        assert_eq!(minutes_for(5), 1);
        assert_eq!(minutes_for(6), 2);
        assert_eq!(minutes_for(8), 2);
        assert_eq!(minutes_for(9), 2);
        assert_eq!(minutes_for(10), 3);
        assert_eq!(minutes_for(20), 5);
    }

    #[test]
    fn the_names_that_are_not_lit_are_listed_in_plain_words() {
        let names = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(not_lit_words(&names(&["a"])), "a isn't lit yet");
        assert_eq!(not_lit_words(&names(&["a", "b"])), "a and b aren't lit yet");
        assert_eq!(
            not_lit_words(&names(&["a", "b", "c"])),
            "a, b and c aren't lit yet"
        );
        assert_eq!(
            not_lit_words(&names(&["a", "b", "c", "d"])),
            "a, b, c and d aren't lit yet"
        );
        assert_eq!(
            not_lit_words(&names(&["a", "b", "c", "d", "e"])),
            "a, b, c and 2 more aren't lit yet"
        );
    }

    #[test]
    fn a_name_starts_in_lowercase_unless_it_is_a_code_name() {
        assert_eq!(lower_start("Uploading a video"), "uploading a video");
        assert_eq!(
            lower_start("looking at past scans"),
            "looking at past scans"
        );
        assert_eq!(lower_start("OAuth login"), "OAuth login");
        assert_eq!(lower_start("GPS tracking"), "GPS tracking");
        assert_eq!(lower_start(""), "");
    }

    #[test]
    fn the_reasons_are_plain_sentences() {
        assert_eq!(Why::Changed.words(), "changed since you understood it");
        assert_eq!(
            Why::ChangedByAgent("Claude Code".to_string()).words(),
            "Claude Code changed this since you understood it"
        );
        assert_eq!(agent_words("claude-code"), "Claude Code");
        assert_eq!(agent_words("codex"), "Codex");
        assert_eq!(agent_words("my\u{1b}[31m  tool"), "my tool");
    }
}
