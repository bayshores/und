//! What a coding agent does in the opened project, as the window shows
//! it: marks on the blocks of the files it just read, searched or
//! edited, and a short list of its last steps.
//!
//! The facts come from the project's trail (`.und/trail.db`, see
//! `und_core::trail`), which the agent's hooks and `und mcp` write. The
//! window asks the trail for new events twice a second. It never writes
//! to it, and it does not make the file.
//!
//! A file that was just saved is marked too, whoever saved it: a person
//! in an editor, or an agent that has no hooks. That fact comes from
//! the operating system (`crate::watch`), not from the trail.

use std::collections::VecDeque;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use und_core::trail::{Trail, TrailEvent, TrailKind};

use crate::watch::Save;

/// How often the window asks the trail for new events.
pub const ASK_EVERY_MS: u64 = 500;

/// How long a block keeps its mark after the agent touched its file.
pub const MARK_MS: i64 = 10_000;

/// The mark gets weaker during its last moments, then it is gone. With
/// "reduce motion" it stays in full and then is gone.
pub const FADE_MS: i64 = 2_000;

/// The list is shown while the agent's last step is younger than this.
pub const LIST_MS: i64 = 10 * 60_000;

/// How many steps the list shows, and how many the window remembers.
pub const LIST_ROWS: usize = 6;
const KEPT: usize = 60;

/// After an edit by the agent, the window waits this long for more
/// edits, then reads the project again so the map shows it as it is.
pub const RESCAN_AFTER_MS: i64 = 1_500;

/// After a saved file the wait is shorter: the map and the list of
/// changes are to follow within a second. Several files saved in a row
/// are read together, once no further one came for this long.
pub const SAVE_QUIET_MS: i64 = 300;

/// Files that are saved again and again without a pause are read after
/// this long all the same.
pub const SAVE_RESCAN_BY_MS: i64 = 2_000;

/// A save and an edit the agent's hooks tell of are the same act when
/// they are this near in time. The block then says "Agent edited this".
const SAME_ACT_MS: i64 = 2_000;

/// The shortest wait before the next look, so that a look which is due
/// in a moment does not turn into a look without a pause.
pub const SHORTEST_WAIT_MS: i64 = 20;

/// What the agent did to a file, for the mark on its block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentDid {
    Read,
    Searched,
    Edited,
    /// The file was saved a moment ago, and the trail does not say by
    /// whom: by a person, or by an agent without hooks.
    Saved,
}

impl AgentDid {
    /// `true` when the file is being changed now, by whoever.
    pub fn edits(self) -> bool {
        matches!(self, AgentDid::Edited | AgentDid::Saved)
    }
}

impl AgentDid {
    fn of(kind: TrailKind) -> Option<AgentDid> {
        match kind {
            TrailKind::Read => Some(AgentDid::Read),
            TrailKind::Search => Some(AgentDid::Searched),
            TrailKind::Edit => Some(AgentDid::Edited),
            _ => None,
        }
    }
}

/// A mark to show now.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentMark {
    /// The file or folder, inside the project.
    pub path: String,
    pub did: AgentDid,
    /// How much of the mark is left, from 1 (all of it) to 0.
    pub left: f32,
    /// `true` when the mark is getting weaker now, or will within one
    /// look at the trail: the picture has to be drawn again and again.
    pub fading: bool,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    /// "Read", "Edited", "Searched for \"cart\"", "Asked the map: callers add".
    pub words: String,
    /// The file or folder, inside the project. `None` for a step that
    /// is about no file.
    pub path: Option<String>,
}

/// The agent's last steps in the opened project.
#[derive(Debug, Default)]
pub struct AgentTrail {
    /// The number of the newest event seen. The next question to the
    /// trail asks for the events after it.
    pub last_id: i64,
    /// Oldest first.
    events: VecDeque<TrailEvent>,
    /// The files that were just saved, each with the time of its last
    /// save. Oldest first.
    saves: Vec<(String, i64)>,
    /// When to read the project again, after an edit by the agent.
    rescan_at: Option<i64>,
    /// When to read it again after a save, and the latest moment for
    /// that when saves keep coming.
    save_rescan_at: Option<i64>,
    save_rescan_by: Option<i64>,
    /// A change of it asks for a new picture.
    shown: Shown,
    /// `true` after the first answer of the trail.
    started: bool,
}

impl AgentTrail {
    /// Adds events the trail gave, oldest first. The events of the
    /// first call were already there when the project was opened: they
    /// are shown, but they do not ask to read the project again.
    pub fn take(&mut self, events: Vec<TrailEvent>, now_ms: i64) {
        let fresh = std::mem::replace(&mut self.started, true);
        for event in events {
            if event.id <= self.last_id {
                continue;
            }
            self.last_id = event.id;
            if fresh && event.kind == TrailKind::Edit {
                self.rescan_at = Some(now_ms + RESCAN_AFTER_MS);
            }
            self.events.push_back(event);
            if self.events.len() > KEPT {
                self.events.pop_front();
            }
        }
    }

    /// Adds what the watcher heard of: files that were saved, deleted
    /// or moved. Each asks to read the project again soon; a saved file
    /// is marked as well.
    pub fn take_saves(&mut self, saves: Vec<Save>, now_ms: i64) {
        if saves.is_empty() {
            return;
        }
        for save in saves {
            self.saves.retain(|(path, _)| path != &save.path);
            if !save.gone {
                self.saves.push((save.path, save.at_ms));
            }
        }
        self.saves.retain(|(_, at)| now_ms - at <= MARK_MS);
        let by = *self
            .save_rescan_by
            .get_or_insert(now_ms + SAVE_RESCAN_BY_MS);
        self.save_rescan_at = Some((now_ms + SAVE_QUIET_MS).min(by));
    }

    /// Asks again to read the project, when it could not be done now.
    pub fn rescan_soon(&mut self, now_ms: i64) {
        self.rescan_at = Some(now_ms + SAVE_QUIET_MS);
    }

    /// `true` once, when the edits and saves have been quiet long
    /// enough to read the project again. One reading covers both.
    pub fn rescan_due(&mut self, now_ms: i64) -> bool {
        let due = |at: Option<i64>| at.is_some_and(|at| now_ms >= at);
        if due(self.rescan_at) || due(self.save_rescan_at) {
            self.rescan_at = None;
            self.save_rescan_at = None;
            self.save_rescan_by = None;
            return true;
        }
        false
    }

    /// The files that are being changed now: saved a moment ago, or
    /// edited by the agent a moment ago. The list of changes names them
    /// first.
    pub fn editing(&self, now_ms: i64) -> Vec<String> {
        self.marks(now_ms, false)
            .into_iter()
            .filter(|mark| mark.did.edits())
            .map(|mark| mark.path)
            .collect()
    }

    /// What there is to mark now: the time, the file or folder and what
    /// was done, in no order. A file can be there more than once.
    fn marked(&self, now_ms: i64) -> Vec<(i64, &str, AgentDid)> {
        let mut marked: Vec<(i64, &str, AgentDid)> = Vec::new();
        for event in self.events.iter().rev() {
            if now_ms - event.at_ms > MARK_MS {
                break;
            }
            if let (Some(path), Some(did)) = (event.path.as_deref(), AgentDid::of(event.kind)) {
                marked.push((event.at_ms, path, did));
            }
        }
        for (path, at) in &self.saves {
            if now_ms - at > MARK_MS {
                continue;
            }
            // The agent's hooks told of this very save: its edit is
            // the fact to show, at the later of the two times.
            let same_act = marked.iter().position(|(edit_at, edited, did)| {
                *did == AgentDid::Edited && edited == path && (*edit_at - at).abs() <= SAME_ACT_MS
            });
            match same_act {
                Some(edit) => marked[edit].0 = marked[edit].0.max(*at),
                None => marked.push((*at, path.as_str(), AgentDid::Saved)),
            }
        }
        marked
    }

    /// The files and folders to mark now, each with the newest thing
    /// the agent did to it. The newest step first. With `fades`, a mark
    /// gets weaker during its last two seconds.
    pub fn marks(&self, now_ms: i64, fades: bool) -> Vec<AgentMark> {
        let mut marked = self.marked(now_ms);
        // The newest first. The sort keeps the order of equal times,
        // and the trail's events come newest first already.
        marked.sort_by_key(|at| std::cmp::Reverse(at.0));
        let mut marks: Vec<AgentMark> = Vec::new();
        for (at_ms, path, did) in marked {
            let age = now_ms - at_ms;
            if marks.iter().any(|mark| mark.path == path) {
                continue;
            }
            let fade_from = MARK_MS - FADE_MS;
            let left = if fades && age > fade_from {
                1.0 - (age - fade_from) as f32 / FADE_MS as f32
            } else {
                1.0
            };
            marks.push(AgentMark {
                path: path.to_string(),
                did,
                left,
                fading: fades && age > fade_from - ASK_EVERY_MS as i64,
            });
        }
        marks
    }

    /// The list: the last steps of the session the agent works in now,
    /// newest first. Empty when its last step is long ago.
    pub fn rows(&self, now_ms: i64) -> Vec<AgentRow> {
        let Some(newest) = self.events.back() else {
            return Vec::new();
        };
        if now_ms - newest.at_ms > LIST_MS {
            return Vec::new();
        }
        self.events
            .iter()
            .rev()
            .filter(|event| event.session == newest.session)
            .filter_map(row_of)
            .take(LIST_ROWS)
            .collect()
    }

    /// The next moment at which what is shown changes by itself: a
    /// mark starts to get weaker or is gone, the list goes away, the
    /// project is to be read again. `None` when nothing will. Until
    /// then, and while the trail gets no new event, there is nothing
    /// for the window to do.
    pub fn next_change(&self, now_ms: i64, fades: bool) -> Option<i64> {
        let mut times: Vec<i64> = Vec::new();
        for (at_ms, _, _) in self.marked(now_ms) {
            if fades {
                times.push(at_ms + MARK_MS - FADE_MS - ASK_EVERY_MS as i64 + 1);
            }
            times.push(at_ms + MARK_MS + 1);
        }
        if let Some(newest) = self.events.back() {
            times.push(newest.at_ms + LIST_MS + 1);
        }
        times.extend(self.rescan_at);
        times.extend(self.save_rescan_at);
        times.into_iter().filter(|&at| at > now_ms).min()
    }

    /// `true` when the marks or the list differ from what the window
    /// showed last. Marks go away by themselves when they get old, so
    /// this is asked at every look at the trail.
    pub fn changed(&mut self, now_ms: i64, fades: bool) -> bool {
        let marks = self
            .marks(now_ms, fades)
            .into_iter()
            .map(|mark| (mark.path, mark.did, mark.fading))
            .collect();
        let now = Shown {
            marks,
            rows: self.rows(now_ms).len(),
            newest: self.events.back().map(|event| event.id),
        };
        if now == self.shown {
            return false;
        }
        self.shown = now;
        true
    }
}

/// What the window showed after the last look at the trail.
#[derive(Debug, Default, PartialEq)]
struct Shown {
    marks: Vec<(String, AgentDid, bool)>,
    rows: usize,
    newest: Option<i64>,
}

/// The words of one step. `None` for a step the list leaves out: the
/// start and end of a session say nothing about the code.
fn row_of(event: &TrailEvent) -> Option<AgentRow> {
    let detail = event.detail.as_deref().unwrap_or("");
    let words = match event.kind {
        TrailKind::Read => "read".to_string(),
        TrailKind::Edit => "changed".to_string(),
        TrailKind::Search if detail.is_empty() => "searched".to_string(),
        TrailKind::Search => format!("searched for \"{detail}\""),
        TrailKind::Ask => format!("asked und \"{detail}\""),
        TrailKind::Prompt => "you asked it something".to_string(),
        TrailKind::Stop => "finished answering".to_string(),
        TrailKind::Start | TrailKind::End => return None,
    };
    Some(AgentRow {
        words,
        path: event.path.clone(),
    })
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// The events of the project's trail after the one numbered `after`,
/// oldest first. With `after` 0 (a project just opened): the newest
/// ones. Empty when the project has no trail, or it cannot be read now.
pub fn ask_trail(root: &Path, after: i64) -> Vec<TrailEvent> {
    let path = Trail::default_path(root);
    if !path.is_file() {
        return Vec::new();
    }
    let Ok(Some(trail)) = Trail::of_project(root) else {
        return Vec::new();
    };
    let events = if after == 0 {
        trail.recent(KEPT)
    } else {
        trail.events_after(after)
    };
    events.unwrap_or_default()
}

/// Stands for the trail's file as it is now: it changes when an event
/// was written. Asked before the trail is opened, so that a look costs
/// nothing while no agent works. `None` when the project has no trail.
pub fn trail_stamp(root: &Path) -> Option<(u128, u64)> {
    let path = Trail::default_path(root);
    let of = |path: &Path| {
        let meta = std::fs::metadata(path).ok()?;
        let written = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some((written.as_millis(), meta.len()))
    };
    let (written, size) = of(&path)?;
    // New events are in the file beside it first (`trail.db-wal`).
    let (beside_written, beside_size) = of(&path.with_extension("db-wal")).unwrap_or((0, 0));
    Some((written.max(beside_written), size + beside_size))
}

/// When the map's file was last written, as a number that changes with
/// every scan. `None` when there is no such file.
pub fn map_stamp(root: &Path) -> Option<u128> {
    let db = und_core::store::Store::default_path(root);
    let written = |path: &Path| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_millis())
    };
    // A scan writes into the file beside it first (`graph.db-wal`).
    let beside = db.with_extension("db-wal");
    written(&db).map(|main| main.max(written(&beside).unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trail that came with a map someone else made is not shown, and
    /// neither are pins or marks that came with it.
    #[test]
    fn the_trail_of_a_map_from_someone_else_is_not_shown() {
        use und_core::catchup::Understood;
        use und_core::pins::Pins;
        use und_core::store::Store;
        use und_core::trail::{NewEvent, Trail};

        let root =
            std::env::temp_dir().join(format!("und-app-foreign-trail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let db = Store::default_path(&root);
        Store::open(&db).unwrap();
        Trail::of_project(&root)
            .unwrap()
            .unwrap()
            .record(&NewEvent {
                session: "theirs".into(),
                agent: "claude-code".into(),
                kind: TrailKind::Edit,
                path: Some("src/a.ts".into()),
                detail: None,
            })
            .unwrap();
        let mut pins = Pins::default();
        pins.add("src/a.ts");
        pins.save(&root).unwrap();
        let mut understood = Understood::default();
        understood.know("src/a.ts", "h1");
        understood.save(&root).unwrap();
        assert_eq!(ask_trail(&root, 0).len(), 1);

        // The map is replaced by one that someone else made.
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        Store::open_as(&db, &und_core::trust::PersonKey::random()).unwrap();
        assert!(!Store::open(&db).unwrap().is_mine());
        assert!(ask_trail(&root, 0).is_empty());
        assert!(Pins::load(&root).unwrap().is_empty());
        assert_eq!(Understood::load(&root).unwrap(), Understood::default());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn event(id: i64, at_ms: i64, kind: TrailKind, path: Option<&str>) -> TrailEvent {
        TrailEvent {
            id,
            at_ms,
            session: "s1".to_string(),
            agent: "claude-code".to_string(),
            kind,
            path: path.map(str::to_string),
            detail: None,
        }
    }

    #[test]
    fn a_file_is_marked_for_ten_seconds_with_the_newest_thing_done_to_it() {
        let mut trail = AgentTrail::default();
        trail.take(
            vec![
                event(1, 1_000, TrailKind::Read, Some("src/a.ts")),
                event(2, 2_000, TrailKind::Read, Some("src/b.ts")),
                event(3, 3_000, TrailKind::Edit, Some("src/a.ts")),
                event(4, 3_500, TrailKind::Prompt, None),
            ],
            3_500,
        );
        let marked = |now_ms: i64| -> Vec<(String, AgentDid)> {
            trail
                .marks(now_ms, true)
                .into_iter()
                .map(|mark| (mark.path, mark.did))
                .collect()
        };
        assert_eq!(
            marked(4_000),
            [
                ("src/a.ts".to_string(), AgentDid::Edited),
                ("src/b.ts".to_string(), AgentDid::Read),
            ]
        );
        // Ten seconds after the read of b, only the edit of a is young enough.
        assert_eq!(
            marked(2_000 + MARK_MS + 1),
            [("src/a.ts".to_string(), AgentDid::Edited)]
        );
        assert!(marked(3_000 + MARK_MS + 1).is_empty());
    }

    #[test]
    fn a_mark_gets_weaker_in_its_last_two_seconds_but_not_with_reduce_motion() {
        let mut trail = AgentTrail::default();
        trail.take(vec![event(1, 0, TrailKind::Read, Some("a.ts"))], 0);
        let at = |now_ms: i64, fades: bool| trail.marks(now_ms, fades)[0].clone();
        assert_eq!((at(5_000, true).left, at(5_000, true).fading), (1.0, false));
        // One look at the trail before the fade, the picture starts to move.
        assert!(at(MARK_MS - FADE_MS - 100, true).fading);
        assert_eq!(at(MARK_MS - FADE_MS / 2, true).left, 0.5);
        // With "reduce motion" the mark is whole until it is gone.
        let still = at(MARK_MS - 1, false);
        assert_eq!((still.left, still.fading), (1.0, false));
    }

    fn saved(path: &str, at_ms: i64) -> Save {
        Save {
            path: path.to_string(),
            at_ms,
            gone: false,
        }
    }

    #[test]
    fn a_saved_file_is_marked_for_ten_seconds_whoever_saved_it() {
        let mut trail = AgentTrail::default();
        trail.take(
            vec![event(1, 1_000, TrailKind::Read, Some("src/a.ts"))],
            1_000,
        );
        trail.take_saves(
            vec![saved("src/a.ts", 2_000), saved("src/b.ts", 2_100)],
            2_100,
        );
        let marked = |trail: &AgentTrail, now_ms: i64| -> Vec<(String, AgentDid)> {
            trail
                .marks(now_ms, true)
                .into_iter()
                .map(|mark| (mark.path, mark.did))
                .collect()
        };
        // The save of a is newer than its read by the agent.
        assert_eq!(
            marked(&trail, 2_200),
            [
                ("src/b.ts".to_string(), AgentDid::Saved),
                ("src/a.ts".to_string(), AgentDid::Saved),
            ]
        );
        assert_eq!(trail.editing(2_200), ["src/b.ts", "src/a.ts"]);
        // Saved again: the ten seconds start again.
        trail.take_saves(vec![saved("src/a.ts", 9_000)], 9_000);
        assert_eq!(
            marked(&trail, 2_100 + MARK_MS + 1),
            [("src/a.ts".to_string(), AgentDid::Saved)]
        );
        assert!(marked(&trail, 9_000 + MARK_MS + 1).is_empty());
        assert!(trail.editing(9_000 + MARK_MS + 1).is_empty());
        // The mark going away wakes the window.
        assert_eq!(
            trail.next_change(9_000 + MARK_MS, false),
            Some(9_000 + MARK_MS + 1)
        );

        // A deleted file is not marked, and loses its mark.
        trail.take_saves(vec![saved("src/c.ts", 30_000)], 30_000);
        let mut gone = saved("src/c.ts", 30_100);
        gone.gone = true;
        trail.take_saves(vec![gone], 30_100);
        assert!(marked(&trail, 30_200).is_empty());
    }

    #[test]
    fn a_save_the_agents_hooks_tell_of_is_the_agents_edit() {
        let mut trail = AgentTrail::default();
        trail.take(vec![], 0);
        // The system tells of the save first, the hook a moment later.
        trail.take_saves(vec![saved("src/a.ts", 5_000)], 5_000);
        trail.take(
            vec![event(1, 5_400, TrailKind::Edit, Some("src/a.ts"))],
            5_400,
        );
        let marks = trail.marks(5_500, false);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].did, AgentDid::Edited);
        // Much later the person saves the same file by hand: that is
        // the newer fact.
        trail.take_saves(vec![saved("src/a.ts", 9_000)], 9_000);
        assert_eq!(trail.marks(9_100, false)[0].did, AgentDid::Saved);
        assert_eq!(trail.editing(9_100), ["src/a.ts"]);
    }

    #[test]
    fn saves_ask_to_read_the_project_once_they_are_quiet() {
        let mut trail = AgentTrail::default();
        trail.take_saves(vec![saved("a.ts", 1_000)], 1_000);
        assert_eq!(trail.next_change(1_000, false), Some(1_000 + SAVE_QUIET_MS));
        assert!(!trail.rescan_due(1_000 + SAVE_QUIET_MS - 1));
        // The next save moves the moment.
        trail.take_saves(vec![saved("b.ts", 1_200)], 1_200);
        assert!(!trail.rescan_due(1_000 + SAVE_QUIET_MS));
        assert!(trail.rescan_due(1_200 + SAVE_QUIET_MS));
        assert!(!trail.rescan_due(1_200 + SAVE_QUIET_MS + 1));

        // Saves without a pause: read after two seconds all the same.
        let mut now = 10_000;
        while now < 10_000 + SAVE_RESCAN_BY_MS {
            trail.take_saves(vec![saved("a.ts", now)], now);
            assert!(!trail.rescan_due(now));
            now += 100;
        }
        assert!(trail.rescan_due(10_000 + SAVE_RESCAN_BY_MS));

        // A deleted file asks too. And one reading covers an edit the
        // agent told of at the same time.
        let mut gone = saved("a.ts", 20_000);
        gone.gone = true;
        trail.take(vec![], 20_000);
        trail.take(
            vec![event(1, 20_000, TrailKind::Edit, Some("a.ts"))],
            20_000,
        );
        trail.take_saves(vec![gone], 20_000);
        assert!(trail.rescan_due(20_000 + SAVE_QUIET_MS));
        assert!(!trail.rescan_due(20_000 + RESCAN_AFTER_MS));
    }

    #[test]
    fn an_event_is_taken_once() {
        let mut trail = AgentTrail::default();
        trail.take(vec![event(1, 10, TrailKind::Read, Some("a.ts"))], 10);
        trail.take(
            vec![
                event(1, 10, TrailKind::Read, Some("a.ts")),
                event(2, 20, TrailKind::Read, Some("b.ts")),
            ],
            20,
        );
        assert_eq!(trail.last_id, 2);
        assert_eq!(trail.rows(30).len(), 2);
    }

    #[test]
    fn the_list_has_the_last_steps_of_one_session_newest_first() {
        let mut trail = AgentTrail::default();
        let mut other = event(1, 100, TrailKind::Read, Some("old.ts"));
        other.session = "s0".to_string();
        let mut search = event(4, 400, TrailKind::Search, Some("src"));
        search.detail = Some("cart".to_string());
        trail.take(
            vec![
                other,
                event(2, 200, TrailKind::Start, None),
                event(3, 300, TrailKind::Read, Some("src/a.ts")),
                search,
            ],
            400,
        );
        let rows = trail.rows(500);
        let words: Vec<&str> = rows.iter().map(|row| row.words.as_str()).collect();
        assert_eq!(words, ["searched for \"cart\"", "read"]);
        assert_eq!(rows[1].path.as_deref(), Some("src/a.ts"));
        // Long after the last step the list is empty again.
        assert!(trail.rows(400 + LIST_MS + 1).is_empty());
        // Never more rows than fit.
        let many = (10..40)
            .map(|id| event(id, 1_000 + id, TrailKind::Read, Some("x.ts")))
            .collect();
        trail.take(many, 2_000);
        assert_eq!(trail.rows(2_000).len(), LIST_ROWS);
    }

    #[test]
    fn a_new_picture_is_asked_for_when_a_mark_comes_or_goes() {
        let mut trail = AgentTrail::default();
        assert!(!trail.changed(0, false));
        trail.take(vec![event(1, 1_000, TrailKind::Read, Some("a.ts"))], 1_000);
        assert!(trail.changed(1_100, false));
        // Nothing new, and the mark is still there.
        assert!(!trail.changed(1_600, false));
        // The mark got old.
        assert!(trail.changed(1_000 + MARK_MS + 1, false));
        assert!(!trail.changed(1_000 + MARK_MS + 600, false));
        // The list goes away later.
        assert!(trail.changed(1_000 + LIST_MS + 1, false));
    }

    #[test]
    fn the_window_is_woken_only_when_what_it_shows_changes() {
        let mut trail = AgentTrail::default();
        // No agent ever worked here: nothing will change by itself.
        assert_eq!(trail.next_change(5_000, true), None);
        trail.take(vec![event(1, 0, TrailKind::Read, Some("a.ts"))], 0);
        // First the mark starts to get weaker, then it is gone, then
        // the list goes away. After that, nothing.
        let fade = MARK_MS - FADE_MS - ASK_EVERY_MS as i64 + 1;
        assert_eq!(trail.next_change(100, true), Some(fade));
        assert_eq!(trail.next_change(fade, true), Some(MARK_MS + 1));
        assert_eq!(trail.next_change(MARK_MS + 1, true), Some(LIST_MS + 1));
        assert_eq!(trail.next_change(LIST_MS + 1, true), None);
        // With "reduce motion" there is no fade to start.
        assert_eq!(trail.next_change(100, false), Some(MARK_MS + 1));
        // An edit that waits for the project to be read again comes first.
        trail.take(vec![], 200);
        trail.take(vec![event(2, 300, TrailKind::Edit, Some("a.ts"))], 300);
        assert_eq!(trail.next_change(400, true), Some(300 + RESCAN_AFTER_MS));
    }

    #[test]
    fn an_edit_by_the_agent_asks_to_read_the_project_again_once_it_is_quiet() {
        let mut trail = AgentTrail::default();
        // What was there when the project opened asks for nothing.
        trail.take(vec![event(1, 1_000, TrailKind::Edit, Some("a.ts"))], 1_000);
        assert!(!trail.rescan_due(60_000));
        trail.take(vec![event(2, 2_000, TrailKind::Edit, Some("a.ts"))], 2_000);
        assert!(!trail.rescan_due(2_100));
        // A second edit moves the moment.
        trail.take(vec![event(3, 3_000, TrailKind::Edit, Some("b.ts"))], 3_000);
        assert!(!trail.rescan_due(2_000 + RESCAN_AFTER_MS));
        assert!(trail.rescan_due(3_000 + RESCAN_AFTER_MS));
        assert!(!trail.rescan_due(3_000 + RESCAN_AFTER_MS + 1));
        // A read asks for nothing.
        trail.take(vec![event(4, 9_000, TrailKind::Read, Some("b.ts"))], 9_000);
        assert!(!trail.rescan_due(99_000));
    }
}
