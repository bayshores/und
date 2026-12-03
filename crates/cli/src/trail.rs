//! `und trail`: the record of what a coding agent read, searched and
//! edited in a project. `record` is started by an agent's hook, `show`
//! is for the person.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde_json::Value;
use und_core::trail::{event_from_hook, Trail, TrailEvent, TrailKind, TrailSession};

/// Adds one line of text to `out`, like `println!` does on the screen.
macro_rules! say {
    ($out:expr) => {
        $out.push('\n')
    };
    ($out:expr, $($arg:tt)*) => {{
        $out.push_str(&format!($($arg)*));
        $out.push('\n');
    }};
}

/// The trail of a project, or `None` when und was never used on it or
/// its map is not the person's own. und does not make its folder in a
/// project just because an agent worked there.
pub fn open(root: &Path) -> Result<Option<Trail>> {
    Trail::of_project(root)
}

/// Reads one hook event from standard input and stores it.
pub fn record_from_stdin(path: Option<PathBuf>, agent: &str) -> Result<bool> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    record(path, agent, &text)
}

/// Stores the hook event in `text`. `false` when there was nothing to
/// store. The project is `path`, else the folder Claude Code names in
/// CLAUDE_PROJECT_DIR, else the folder the event itself names.
/// The project an event is about: `path`, else the folder Claude Code
/// names in CLAUDE_PROJECT_DIR (`project_dir`), else the folder the event
/// itself names (`cwd`). That last one comes with the agent's work, so
/// one whose text names a network place or a device is not looked at:
/// `None` then, and nothing is done for the event.
pub(crate) fn event_root(
    path: Option<PathBuf>,
    project_dir: Option<PathBuf>,
    hook: &Value,
) -> Result<Option<PathBuf>> {
    if let Some(root) = path.or(project_dir) {
        return Ok(Some(root));
    }
    let cwd = hook.get("cwd").and_then(Value::as_str).context(
        "the event does not say which project it is about. Give the folder with --path.",
    )?;
    Ok(und_core::path_text::is_plain(cwd).then(|| PathBuf::from(cwd)))
}

pub fn record(path: Option<PathBuf>, agent: &str, text: &str) -> Result<bool> {
    let hook: Value = serde_json::from_str(text).context("the event is not valid JSON. The agent's hook should send one JSON object on standard input.")?;
    let project_dir = std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from);
    let Some(root) = event_root(path, project_dir, &hook)? else {
        return Ok(false);
    };
    let Some(trail) = open(&root)? else {
        return Ok(false);
    };
    let Some(event) = event_from_hook(&root, agent, &hook) else {
        return Ok(false);
    };
    trail.record(&event)?;
    Ok(true)
}

/// The session named `wanted`: its full name, the start of it, or
/// `last` for the newest one.
pub fn find_session<'a>(sessions: &'a [TrailSession], wanted: &str) -> Result<&'a TrailSession> {
    if wanted == "last" {
        return sessions.first().context("no session is recorded yet");
    }
    let found: Vec<&TrailSession> = sessions
        .iter()
        .filter(|s| s.session.starts_with(wanted))
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => bail!("no session starts with `{wanted}`. Run `und trail show` to list them"),
        many => bail!(
            "{} sessions start with `{wanted}`. Give more of the name",
            many.len()
        ),
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `just now`, `5 minutes ago`, `2 hours ago`, `3 days ago`.
pub(crate) fn ago(then_ms: i64, now_ms: i64) -> String {
    let minutes = ((now_ms - then_ms).max(0) / 60_000) as usize;
    match minutes {
        0 => "just now".to_string(),
        1..=59 => format!("{} ago", count(minutes, "minute", "minutes")),
        60..=1439 => format!("{} ago", count(minutes / 60, "hour", "hours")),
        _ => format!("{} ago", count(minutes / 1440, "day", "days")),
    }
}

/// The list of sessions, newest first.
pub fn sessions_text(sessions: &[TrailSession]) -> String {
    sessions_text_at(sessions, now_ms())
}

fn sessions_text_at(sessions: &[TrailSession], now_ms: i64) -> String {
    let mut out = String::new();
    if sessions.is_empty() {
        say!(out, "No agent session is recorded for this project yet.");
        say!(
            out,
            "The Claude Code plugin records what the agent reads, searches and edits. The README section \"See what your agent did\" explains how it works."
        );
        return out;
    }
    say!(
        out,
        "{}, newest first.\n",
        count(sessions.len(), "session", "sessions")
    );
    for session in sessions {
        say!(
            out,
            "{}  {}  {}",
            session.session,
            session.agent,
            ago(session.last_ms, now_ms)
        );
        say!(
            out,
            "    {}: read {}, edited {}",
            count(session.events, "event", "events"),
            count(session.files_read, "file", "files"),
            count(session.files_edited, "file", "files")
        );
    }
    say!(
        out,
        "\nTo see one session, run `und trail show <the start of its name>` or `und trail show last`."
    );
    out
}

/// One session, event by event. The time of each is counted from the
/// first event, as minutes:seconds.
pub fn events_text(session: &TrailSession, events: &[TrailEvent]) -> String {
    let mut out = String::new();
    say!(
        out,
        "Session {} of {}: {}, read {}, edited {}.\n",
        session.session,
        session.agent,
        count(events.len(), "event", "events"),
        count(session.files_read, "file", "files"),
        count(session.files_edited, "file", "files")
    );
    for event in events {
        let seconds = (event.at_ms - session.first_ms).max(0) / 1000;
        let time = format!("+{}:{:02}", seconds / 60, seconds % 60);
        let path = event.path.as_deref();
        let detail = event.detail.as_deref();
        let what = match event.kind {
            TrailKind::Read => format!("read     {}", path.unwrap_or("")),
            TrailKind::Edit => format!("edited   {}", path.unwrap_or("")),
            TrailKind::Search => format!(
                "searched {} for \"{}\"",
                path.unwrap_or("the project"),
                detail.unwrap_or("")
            ),
            TrailKind::Ask => format!("asked the map: {}", detail.unwrap_or("")),
            TrailKind::Prompt => "you sent a prompt".to_string(),
            TrailKind::Start => "the session started".to_string(),
            TrailKind::Stop => "the agent finished its answer".to_string(),
            TrailKind::End => "the session ended".to_string(),
        };
        say!(out, "{time:>8}  {what}");
    }
    out
}

#[cfg(test)]
mod tests {
    use und_core::store::{Store, DATA_DIR};

    use super::*;

    fn project(name: &str, used: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("und-cli-trail-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        if used {
            // A project und was used on has a map of the person's own.
            Store::open(&Store::default_path(&dir)).unwrap();
        }
        // The real folder, as an agent would name it.
        dir.canonicalize().unwrap()
    }

    fn hook(root: &Path, session: &str, tool: &str, file: &str) -> String {
        serde_json::json!({
            "session_id": session,
            "hook_event_name": "PostToolUse",
            "cwd": root,
            "tool_name": tool,
            "tool_input": { "file_path": root.join(file) },
        })
        .to_string()
    }

    /// The folder an event names is looked at only when its text names
    /// no network place: else the event is about no project, and nothing
    /// is recorded or added. A folder the person or Claude Code named
    /// wins over it.
    #[test]
    fn an_event_in_a_network_folder_is_about_no_project() {
        let event = |cwd: &str| serde_json::json!({ "session_id": "s", "cwd": cwd });
        assert_eq!(
            event_root(None, None, &event("\\\\host\\share\\app")).unwrap(),
            None
        );
        assert_eq!(
            event_root(None, None, &event("//host/share/app")).unwrap(),
            None
        );
        assert_eq!(
            event_root(None, None, &event("/work/app")).unwrap(),
            Some(PathBuf::from("/work/app"))
        );
        assert_eq!(
            event_root(
                None,
                Some(PathBuf::from("/work/app")),
                &event("\\\\host\\share\\app")
            )
            .unwrap(),
            Some(PathBuf::from("/work/app"))
        );
        assert!(event_root(None, None, &serde_json::json!({})).is_err());
    }

    #[test]
    fn records_a_read_and_an_edit_and_shows_them_in_order() {
        let root = project("show", true);
        let path = Some(root.clone());
        assert!(record(
            path.clone(),
            "claude-code",
            &hook(&root, "abc-1", "Read", "src/a.ts")
        )
        .unwrap());
        assert!(record(
            path.clone(),
            "claude-code",
            &hook(&root, "abc-1", "Edit", "src/b.ts")
        )
        .unwrap());
        // A tool that touches no file is not stored.
        assert!(!record(
            path.clone(),
            "claude-code",
            &hook(&root, "abc-1", "Bash", "x")
        )
        .unwrap());

        let trail = open(&root).unwrap().unwrap();
        let sessions = trail.sessions().unwrap();
        let session = find_session(&sessions, "abc").unwrap();
        assert_eq!(find_session(&sessions, "last").unwrap().session, "abc-1");
        assert!(find_session(&sessions, "zzz").is_err());
        let text = events_text(session, &trail.events(&session.session).unwrap());
        let read = text.find("read     src/a.ts").expect(&text);
        let edit = text.find("edited   src/b.ts").expect(&text);
        assert!(read < edit, "{text}");
        assert!(text.contains("read 1 file, edited 1 file"), "{text}");
        let list = sessions_text(&sessions);
        assert!(list.contains("abc-1  claude-code  just now"), "{list}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_broken_event_is_an_error_here_and_stores_nothing() {
        let root = project("broken", true);
        assert!(record(Some(root.clone()), "claude-code", "not json {").is_err());
        assert!(open(&root).unwrap().unwrap().sessions().unwrap().is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn nothing_is_stored_in_a_project_und_was_never_used_on() {
        let root = project("unused", false);
        let stored = record(
            Some(root.clone()),
            "claude-code",
            &hook(&root, "s", "Read", "src/a.ts"),
        )
        .unwrap();
        assert!(!stored);
        assert!(!root.join(DATA_DIR).exists());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn says_how_long_ago_in_plain_words() {
        let minute = 60_000;
        assert_eq!(ago(0, 30_000), "just now");
        assert_eq!(ago(0, minute), "1 minute ago");
        assert_eq!(ago(0, 59 * minute), "59 minutes ago");
        assert_eq!(ago(0, 60 * minute), "1 hour ago");
        assert_eq!(ago(0, 49 * 60 * minute), "2 days ago");
    }
}
