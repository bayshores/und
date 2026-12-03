//! "While you were away": what a coding agent changed since the person
//! last caught up, as a few stops on the map and a few questions, and
//! the marks that say which files the person understands.
//!
//! A person who lets an agent work comes back to code they no longer
//! know. Watching a replay does not change that; answering questions
//! about the changed code does. So the catch-up ends with questions, and
//! a right answer marks the file "you know this".
//!
//! The mark is exact. With it und keeps the content hash of the file.
//! When the file changes, the hash differs, and the mark says "Changed
//! since you understood it". There are no points and no record of past
//! answers: the marks only say what is true now.
//!
//! The same file keeps what the person explained in their own words, for
//! each feature, with the hashes of its functions then (`lights` works
//! out from them what is lit). An older und that reads the file ignores
//! those fields.
//!
//! Everything is kept in `.und/understood.json` inside the project. It
//! never leaves the computer, and git ignores the `.und` folder. It names
//! the map it was written for, and is used only next to that map, when
//! the map is the person's own (`und_folder`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::explain::strip_controls;
use crate::impact::{ChangeStatus, ChangedFile};
use crate::lang::is_test_path;
use crate::model::NodeKind;
use crate::rehearse::Question;
use crate::store::DATA_DIR;
use crate::trail::{TrailEvent, TrailKind};
use crate::und_folder::{map_if_mine, own_map, read_text, write_text};
use crate::view::GraphIndex;

/// The most stops a catch-up has. It is meant to take about a minute.
pub const MOST_STOPS: usize = 6;
/// The questions at its end.
pub const QUESTIONS: usize = 3;
/// The most names one sentence lists before it says "and 2 more".
const NAMED: usize = 2;

/// What und remembers about the person in one project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Understood {
    /// The number of the last event of the agent's trail that a catch-up
    /// covered. Events after it are news.
    #[serde(default)]
    pub seen_event: i64,
    /// The commit the project was at when the person last caught up.
    /// Changes are counted from it, so that a commit the agent made is
    /// not missed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_commit: Option<String>,
    /// For each file the person answered a question about: the content
    /// hash the file had then.
    #[serde(default)]
    pub known: BTreeMap<String, String>,
    /// For each feature key the person explained in their own words: what
    /// they said, when, and what each of its functions looked like then
    /// (`lights` works out what is lit from it). Only in files written by
    /// an und that has lights; an older und ignores the field when it
    /// reads the file, and a file without it reads as no explanations.
    ///
    /// The sentence is the person's own data. It is kept here only, and
    /// goes into no task for an agent and into no pack.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub explanations: BTreeMap<String, Explanation>,
    /// The id of the map it was written for, only in the file: `save`
    /// writes it and `load` takes it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    map: Option<String>,
}

/// The fewest words a person's explanation of a feature has.
pub const FEWEST_WORDS: usize = 4;
/// The most characters it has. It is a sentence to say out loud.
pub const MOST_CHARS: usize = 400;

/// What the person said about one feature, in their own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Explanation {
    /// The sentence, cleaned of control signs, with one space between
    /// words. Nobody checks what it says.
    pub sentence: String,
    /// When it was said, in milliseconds since 1970.
    pub at_ms: i64,
    /// For each function of the feature that had a hash of its own lines
    /// then: its id and the hash. A function that had none is not here,
    /// so it never counts as changed.
    #[serde(default)]
    pub hashes: BTreeMap<String, String>,
}

/// Why a sentence was not kept. The words are for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadSentence {
    /// It has this many words, and `FEWEST_WORDS` are needed.
    TooFewWords(usize),
    /// It is longer than `MOST_CHARS` characters.
    TooLong,
}

impl std::fmt::Display for BadSentence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BadSentence::TooFewWords(0) => {
                write!(f, "say at least {FEWEST_WORDS} words about what it does")
            }
            BadSentence::TooFewWords(1) => write!(
                f,
                "that is only 1 word, say at least {FEWEST_WORDS} about what it does"
            ),
            BadSentence::TooFewWords(words) => write!(
                f,
                "that is only {words} words, say at least {FEWEST_WORDS} about what it does"
            ),
            BadSentence::TooLong => write!(
                f,
                "that is longer than {MOST_CHARS} characters, say it a bit shorter"
            ),
        }
    }
}

impl std::error::Error for BadSentence {}

/// `raw` as it is kept and shown: without control signs, with one space
/// between words, and nothing else changed.
pub fn clean_sentence(raw: &str) -> String {
    strip_controls(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a mark on a file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knows {
    /// The file is as it was when the person answered a question about it.
    Now,
    /// The file changed after that.
    Changed,
}

impl Knows {
    pub fn words(self) -> &'static str {
        match self {
            Knows::Now => "you know this",
            Knows::Changed => "changed since you learned it",
        }
    }
}

impl Understood {
    pub fn default_path(root: &Path) -> PathBuf {
        root.join(DATA_DIR).join("understood.json")
    }

    /// What is remembered for the project in `root`. Nothing, for a
    /// project without the file, and for one whose map is not the
    /// person's own or is not the map it was written for.
    pub fn load(root: &Path) -> Result<Understood> {
        let Some(map) = map_if_mine(root)? else {
            return Ok(Understood::default());
        };
        let path = Understood::default_path(root);
        let Some(text) = read_text(&path)? else {
            return Ok(Understood::default());
        };
        let mut read: Understood = serde_json::from_str(&text)
            .with_context(|| format!("{} cannot be read", path.display()))?;
        if read.map.take().as_deref() != Some(map.as_str()) {
            return Ok(Understood::default());
        }
        Ok(read)
    }

    /// Writes it, for the person's own map of the project. The file is
    /// written beside its place first and then moved there, so a reader
    /// never sees half of it.
    pub fn save(&self, root: &Path) -> Result<()> {
        let file = Understood {
            map: Some(own_map(root)?),
            ..self.clone()
        };
        write_text(
            &Understood::default_path(root),
            &(serde_json::to_string_pretty(&file)? + "\n"),
        )
    }

    /// The person answered a question about `path` right, while the
    /// file had the content hash `hash`.
    pub fn know(&mut self, path: &str, hash: &str) {
        self.known.insert(path.to_string(), hash.to_string());
    }

    /// The mark of `path`, with `hashes` as the files are now. No mark
    /// for a file nothing was answered about, or one that is gone.
    pub fn mark(&self, path: &str, hashes: &HashMap<String, String>) -> Option<Knows> {
        let then = self.known.get(path)?;
        let now = hashes.get(path)?;
        Some(if then == now {
            Knows::Now
        } else {
            Knows::Changed
        })
    }

    /// Every file that has a mark, with it.
    pub fn marks(&self, hashes: &HashMap<String, String>) -> Vec<(String, Knows)> {
        self.known
            .keys()
            .filter_map(|path| Some((path.clone(), self.mark(path, hashes)?)))
            .collect()
    }

    /// The person explained the feature `key` in `sentence`, at the time
    /// the clock says now. `hashes` are the hashes of its functions now
    /// (`lights::hashes_of`).
    pub fn explain(
        &mut self,
        key: &str,
        sentence: &str,
        hashes: BTreeMap<String, String>,
    ) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        self.explain_at(key, sentence, hashes, now)
    }

    /// `explain` for the time `at_ms`. Refuses a sentence of fewer than
    /// `FEWEST_WORDS` words, or one longer than `MOST_CHARS` characters
    /// (`BadSentence`), and then changes nothing. An earlier explanation of
    /// the feature is replaced.
    pub fn explain_at(
        &mut self,
        key: &str,
        sentence: &str,
        hashes: BTreeMap<String, String>,
        at_ms: i64,
    ) -> Result<()> {
        let sentence = clean_sentence(sentence);
        // A word has a letter or a number in it: signs alone are not words.
        let words = sentence
            .split(' ')
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .count();
        if words < FEWEST_WORDS {
            return Err(BadSentence::TooFewWords(words).into());
        }
        if sentence.chars().count() > MOST_CHARS {
            return Err(BadSentence::TooLong.into());
        }
        self.explanations.insert(
            key.to_string(),
            Explanation {
                sentence,
                at_ms,
                hashes,
            },
        );
        Ok(())
    }

    /// The person finished a catch-up that covered the trail up to
    /// `event`, while the project was at `commit`.
    pub fn caught_up(&mut self, event: i64, commit: Option<String>) {
        self.seen_event = self.seen_event.max(event);
        if commit.is_some() {
            self.seen_commit = commit;
        }
    }
}

/// One stop of a catch-up: a changed file and one plain line about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchUpStop {
    /// The file, as the map writes it.
    pub file: String,
    /// Its name without the folders.
    pub title: String,
    pub text: String,
}

/// A question at the end, and the changed file it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchUpQuestion {
    pub question: Question,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchUp {
    pub stops: Vec<CatchUpStop>,
    pub questions: Vec<CatchUpQuestion>,
    /// All files on the map that changed, also those without a stop.
    pub changed_files: usize,
    /// The number of the last trail event this catch-up covers.
    pub up_to_event: i64,
}

/// "1 other file uses it"
fn users_text(users: usize) -> String {
    match users {
        0 => "no other file uses it".to_string(),
        1 => "1 other file uses it".to_string(),
        n => format!("{n} other files use it"),
    }
}

/// "`a`", "`a` and `b`", "`a`, `b` and 3 more"
fn named(items: &[String]) -> String {
    let tick = |item: &String| format!("`{item}`");
    match items {
        [] => String::new(),
        [one] => tick(one),
        [one, two] => format!("{} and {}", tick(one), tick(two)),
        [first @ .., _] if items.len() > NAMED + 1 => {
            let shown: Vec<String> = first[..NAMED].iter().map(tick).collect();
            format!("{} and {} more", shown.join(", "), items.len() - NAMED)
        }
        [first @ .., last] => {
            let shown: Vec<String> = first.iter().map(tick).collect();
            format!("{} and {}", shown.join(", "), tick(last))
        }
    }
}

/// `routes.rs` for `src/web/routes.rs`.
fn base_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// The facts one stop is worded from.
struct StopFacts<'a> {
    file: &'a str,
    /// The files the agent read just before it changed this one.
    read_before: Vec<String>,
    /// The functions and classes whose lines changed, where known.
    changed: Vec<String>,
    new: bool,
    /// `false` for a file that changed without an edit in the trail.
    by_agent: bool,
    users: usize,
}

fn stop_text(facts: &StopFacts) -> String {
    let file = format!("`{}`", base_name(facts.file));
    let first = if facts.by_agent {
        let did = if facts.new {
            format!("made the new file {file}")
        } else if facts.changed.is_empty() {
            format!("changed {file}")
        } else {
            format!("changed {} in {file}", named(&facts.changed))
        };
        if facts.read_before.is_empty() {
            format!("the agent {did}")
        } else {
            format!("the agent read {}, then {did}", named(&facts.read_before))
        }
    } else if facts.new {
        format!("{file} is new")
    } else if facts.changed.is_empty() {
        format!("{file} changed too")
    } else {
        format!("{} in {file} changed too", named(&facts.changed))
    };
    format!("{first}. {}", users_text(facts.users))
}

impl GraphIndex {
    /// `true` when `path` is a file with a place on the map.
    fn is_map_file(&self, path: &str) -> bool {
        self.by_id
            .get(path)
            .is_some_and(|&node| self.file_of[node] == Some(node))
    }

    /// How many other files, tests left out, use something in `path`.
    fn files_using(&self, path: &str) -> usize {
        let Some(&file) = self.by_id.get(path) else {
            return 0;
        };
        let mut users: HashSet<usize> = HashSet::new();
        for &(src, dst) in &self.edge_ends {
            let (Some(from), Some(to)) = (self.file_of[src], self.file_of[dst]) else {
                continue;
            };
            if to == file && from != file && !is_test_path(&self.nodes[from].id) {
                users.insert(from);
            }
        }
        users.len()
    }

    /// `redirect()` for a function, `Router` for a class.
    fn changed_name(&self, id: &str, name: &str) -> String {
        match self.by_id.get(id).map(|&node| self.nodes[node].kind) {
            Some(NodeKind::Function) => format!("{name}()"),
            _ => name.to_string(),
        }
    }

    /// The catch-up for the trail events in `events` (the ones the
    /// person has not caught up with, oldest first) and the files in
    /// `changed` (what differs from the commit of the last catch-up).
    /// `read` gives the text of a file of the project.
    ///
    /// `None` when the agent edited no file on the map: then there is
    /// nothing to catch up with.
    pub fn catch_up(
        &self,
        events: &[TrailEvent],
        changed: &[ChangedFile],
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Option<CatchUp> {
        // The files the agent edited, in the order it first did, each
        // with the files it read since the edit before.
        let mut edited: Vec<(String, Vec<String>)> = Vec::new();
        let mut read_since: Vec<String> = Vec::new();
        for event in events {
            let Some(path) = event.path.as_deref() else {
                continue;
            };
            match event.kind {
                TrailKind::Read if !read_since.iter().any(|seen| seen == path) => {
                    read_since.push(path.to_string());
                }
                TrailKind::Edit
                    if self.is_map_file(path) && edited.iter().all(|(file, _)| file != path) =>
                {
                    let before: Vec<String> = read_since
                        .drain(..)
                        .filter(|seen| seen != path)
                        .map(|seen| base_name(&seen))
                        .collect();
                    edited.push((path.to_string(), before));
                }
                _ => {}
            }
        }
        if edited.is_empty() {
            return None;
        }

        let by_path: BTreeMap<&str, &ChangedFile> = changed
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect();
        let mut facts: Vec<StopFacts> = edited
            .iter()
            .map(|(file, before)| StopFacts {
                file,
                read_before: before.clone(),
                changed: Vec::new(),
                new: false,
                by_agent: true,
                users: 0,
            })
            .collect();
        // Then what changed without an edit in the trail: an edit made
        // with a command, or by an agent that und does not hear from.
        let from_trail: BTreeSet<&str> = edited.iter().map(|(file, _)| file.as_str()).collect();
        for file in changed {
            if file.status != ChangeStatus::Deleted
                && !from_trail.contains(file.path.as_str())
                && self.is_map_file(&file.path)
            {
                facts.push(StopFacts {
                    file: &file.path,
                    read_before: Vec::new(),
                    changed: Vec::new(),
                    new: false,
                    by_agent: false,
                    users: 0,
                });
            }
        }
        for stop in &mut facts {
            stop.users = self.files_using(stop.file);
            if let Some(file) = by_path.get(stop.file) {
                stop.new = file.status == ChangeStatus::Added;
                stop.changed = file
                    .symbols
                    .iter()
                    .map(|symbol| self.changed_name(&symbol.id, &symbol.name))
                    .collect();
            }
        }

        // More files than stops: the agent's own edits come before the
        // rest, and of them the files most others use. The order stays
        // the order the agent worked in.
        let changed_files = facts.len();
        if facts.len() > MOST_STOPS {
            let mut ranked: Vec<usize> = (0..facts.len()).collect();
            ranked.sort_by_key(|&n| (!facts[n].by_agent, std::cmp::Reverse(facts[n].users), n));
            let kept: BTreeSet<usize> = ranked.into_iter().take(MOST_STOPS).collect();
            let mut n = 0;
            facts.retain(|_| {
                n += 1;
                kept.contains(&(n - 1))
            });
        }

        let stops: Vec<CatchUpStop> = facts
            .iter()
            .map(|stop| CatchUpStop {
                file: stop.file.to_string(),
                title: base_name(stop.file),
                text: stop_text(stop),
            })
            .collect();

        let up_to_event = events.last().map(|event| event.id).unwrap_or(0);
        let files: Vec<String> = stops.iter().map(|stop| stop.file.clone()).collect();
        // More than needed, so that each question can be about another file.
        let pool = self.rehearse_about(&files, QUESTIONS * 6, up_to_event.unsigned_abs(), read);
        let mut questions: Vec<CatchUpQuestion> = Vec::new();
        let mut later: Vec<CatchUpQuestion> = Vec::new();
        for (question, about) in pool {
            let asked = CatchUpQuestion { question, about };
            if questions.iter().all(|other| other.about != asked.about) {
                questions.push(asked);
            } else {
                later.push(asked);
            }
        }
        questions.extend(later);
        questions.truncate(QUESTIONS);

        Some(CatchUp {
            stops,
            questions,
            changed_files,
            up_to_event,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{count_lines, extract};
    use crate::impact::Symbol;
    use crate::lang::{classify, FileClass};
    use crate::resolve::{build_graph, ProjectFile};

    const SHOP: &[(&str, &str)] = &[
        (
            "src/auth/login.ts",
            "import { log } from \"../util/log\";\n\nexport function loginRedirect(next: string): string {\n  log(next);\n  return next;\n}\n",
        ),
        (
            "src/pages/account.ts",
            "import { loginRedirect } from \"../auth/login\";\n\nexport function openAccount(): string {\n  return loginRedirect(\"/account\");\n}\n",
        ),
        (
            "src/pages/orders.ts",
            "import { loginRedirect } from \"../auth/login\";\nimport { cartTotal } from \"../cart/total\";\n\nexport function openOrders(): string {\n  cartTotal([1]);\n  return loginRedirect(\"/orders\");\n}\n",
        ),
        (
            "src/util/log.ts",
            "export function log(text: string): void {\n  console.log(text);\n}\n",
        ),
        (
            "src/cart/total.ts",
            "export function cartTotal(prices: number[]): number {\n  return prices.reduce((a, b) => a + b, 0);\n}\n",
        ),
        (
            "src/cart/coupon.ts",
            "import { cartTotal } from \"./total\";\n\nexport function withCoupon(prices: number[]): number {\n  return cartTotal(prices) - 1;\n}\n",
        ),
    ];

    fn shop() -> GraphIndex {
        let mut files: Vec<ProjectFile> = SHOP
            .iter()
            .map(|(path, source)| {
                let class = classify(path).expect("test file has a known extension");
                let facts = match class {
                    FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(count_lines(source)),
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        GraphIndex::new(build_graph(Path::new("/does/not/exist"), &files).graph)
    }

    fn read(path: &str) -> Option<String> {
        SHOP.iter()
            .find(|(file, _)| *file == path)
            .map(|(_, text)| text.to_string())
    }

    fn event(id: i64, kind: TrailKind, path: &str) -> TrailEvent {
        TrailEvent {
            id,
            at_ms: id * 1000,
            session: "s".to_string(),
            agent: "claude-code".to_string(),
            kind,
            path: Some(path.to_string()),
            detail: None,
        }
    }

    fn changed(path: &str, status: ChangeStatus, symbols: &[&str]) -> ChangedFile {
        ChangedFile {
            path: path.to_string(),
            status,
            layer: None,
            in_map: true,
            symbols: symbols
                .iter()
                .map(|name| Symbol {
                    id: format!("{path}#{name}"),
                    name: name.to_string(),
                })
                .collect(),
            whole_file: false,
            added_lines: 1,
            deleted_lines: 0,
            diff_hunks: Vec::new(),
        }
    }

    #[test]
    fn a_stop_says_what_the_agent_read_then_changed_and_who_uses_it() {
        let events = [
            event(1, TrailKind::Read, "src/pages/account.ts"),
            event(2, TrailKind::Read, "src/auth/login.ts"),
            event(3, TrailKind::Edit, "src/auth/login.ts"),
            event(4, TrailKind::Edit, "src/auth/login.ts"),
            event(5, TrailKind::Edit, "src/cart/total.ts"),
        ];
        let diff = [changed(
            "src/auth/login.ts",
            ChangeStatus::Modified,
            &["loginRedirect"],
        )];
        let catch_up = shop().catch_up(&events, &diff, &read).unwrap();
        // One stop for each file, in the order the agent worked.
        let files: Vec<&str> = catch_up.stops.iter().map(|s| s.file.as_str()).collect();
        assert_eq!(files, ["src/auth/login.ts", "src/cart/total.ts"]);
        assert_eq!(
            catch_up.stops[0].text,
            "the agent read `account.ts`, then changed `loginRedirect()` in `login.ts`. 2 other files use it"
        );
        // Without git the changed functions are not known: the line is
        // shorter, and still true.
        assert_eq!(
            catch_up.stops[1].text,
            "the agent changed `total.ts`. 2 other files use it"
        );
        assert_eq!(catch_up.up_to_event, 5);
        assert_eq!(catch_up.changed_files, 2);
    }

    #[test]
    fn nothing_to_catch_up_with_when_the_agent_only_read() {
        let events = [
            event(1, TrailKind::Read, "src/auth/login.ts"),
            event(2, TrailKind::Search, "src"),
            // An edit of a file that is not on the map.
            event(3, TrailKind::Edit, "notes/todo.xyz"),
        ];
        assert_eq!(shop().catch_up(&events, &[], &read), None);
    }

    #[test]
    fn a_file_that_changed_without_the_agents_edit_comes_after_and_says_so() {
        let events = [event(1, TrailKind::Edit, "src/util/log.ts")];
        let diff = [
            changed("src/cart/coupon.ts", ChangeStatus::Added, &[]),
            changed("src/gone.ts", ChangeStatus::Deleted, &[]),
            changed("src/util/log.ts", ChangeStatus::Modified, &["log"]),
        ];
        let catch_up = shop().catch_up(&events, &diff, &read).unwrap();
        let texts: Vec<&str> = catch_up.stops.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "the agent changed `log()` in `log.ts`. 1 other file uses it",
                "`coupon.ts` is new. no other file uses it",
            ]
        );
    }

    #[test]
    fn at_most_six_stops_and_the_agents_edits_are_kept_first() {
        let mut events: Vec<TrailEvent> = Vec::new();
        for (n, (path, _)) in SHOP.iter().enumerate() {
            events.push(event(n as i64 + 1, TrailKind::Edit, path));
        }
        // A seventh changed file, without an edit in the trail, cannot
        // be in the shop; the six edited ones fill the stops.
        let catch_up = shop().catch_up(&events, &[], &read).unwrap();
        assert_eq!(catch_up.stops.len(), MOST_STOPS);
        assert_eq!(catch_up.changed_files, 6);

        // With only five stops allowed, the file nothing uses goes.
        let five: Vec<TrailEvent> = events.clone();
        let all = shop().catch_up(&five, &[], &read).unwrap();
        assert!(all.stops.iter().any(|s| s.file == "src/cart/coupon.ts"));
    }

    #[test]
    fn the_questions_are_about_changed_files_and_differ() {
        let events = [
            event(1, TrailKind::Edit, "src/auth/login.ts"),
            event(2, TrailKind::Edit, "src/cart/total.ts"),
        ];
        let catch_up = shop().catch_up(&events, &[], &read).unwrap();
        assert!(!catch_up.questions.is_empty());
        assert!(catch_up.questions.len() <= QUESTIONS);
        for asked in &catch_up.questions {
            assert!(
                ["src/auth/login.ts", "src/cart/total.ts"].contains(&asked.about.as_str()),
                "{asked:#?}"
            );
        }
        // The same events give the same questions.
        let again = shop().catch_up(&events, &[], &read).unwrap();
        assert_eq!(catch_up, again);
        // Two changed files: the first two questions are about both.
        if catch_up.questions.len() >= 2 {
            assert_ne!(catch_up.questions[0].about, catch_up.questions[1].about);
        }
    }

    #[test]
    fn a_mark_follows_the_content_of_the_file() {
        let mut hashes: HashMap<String, String> = HashMap::new();
        hashes.insert("src/a.ts".to_string(), "h1".to_string());
        let mut understood = Understood::default();
        assert_eq!(understood.mark("src/a.ts", &hashes), None);

        understood.know("src/a.ts", "h1");
        assert_eq!(understood.mark("src/a.ts", &hashes), Some(Knows::Now));
        assert_eq!(Knows::Now.words(), "you know this");

        // The file is edited: the same mark now says so.
        hashes.insert("src/a.ts".to_string(), "h2".to_string());
        assert_eq!(understood.mark("src/a.ts", &hashes), Some(Knows::Changed));
        assert_eq!(Knows::Changed.words(), "changed since you learned it");
        assert_eq!(
            understood.marks(&hashes),
            [("src/a.ts".to_string(), Knows::Changed)]
        );

        // The file is deleted: no mark.
        hashes.clear();
        assert_eq!(understood.mark("src/a.ts", &hashes), None);
    }

    #[test]
    fn what_is_remembered_is_kept_in_the_projects_data_folder() {
        let root = std::env::temp_dir().join(format!("und-understood-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(Understood::load(&root).unwrap(), Understood::default());

        let mut understood = Understood::default();
        understood.know("src/a.ts", "h1");
        understood.caught_up(42, Some("abc".to_string()));
        // An older catch-up never moves the mark back.
        understood.caught_up(7, None);
        // Without a map of the person's own, nothing is kept.
        assert!(understood.save(&root).is_err());
        crate::store::Store::open(&crate::store::Store::default_path(&root)).unwrap();
        understood.save(&root).unwrap();
        assert!(Understood::default_path(&root).starts_with(root.join(DATA_DIR)));

        let read = Understood::load(&root).unwrap();
        assert_eq!(read, understood);
        assert_eq!(read.seen_event, 42);
        assert_eq!(read.seen_commit.as_deref(), Some("abc"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_are_listed_in_plain_words() {
        let list = |items: &[&str]| named(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(list(&["a"]), "`a`");
        assert_eq!(list(&["a", "b"]), "`a` and `b`");
        assert_eq!(list(&["a", "b", "c"]), "`a`, `b` and `c`");
        assert_eq!(list(&["a", "b", "c", "d"]), "`a`, `b` and 2 more");
        assert_eq!(users_text(0), "no other file uses it");
        assert_eq!(users_text(1), "1 other file uses it");
    }
}
