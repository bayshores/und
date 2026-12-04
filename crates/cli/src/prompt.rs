//! `und prompt-pack`: the `und pack` list for the prompt a person just
//! sent. An agent's hook starts it and adds what it prints to what the
//! agent sees, so the agent has the list without calling a tool.
//!
//! It adds text to every prompt, so it is off until the person turns it
//! on in the plugin's settings.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;
use und_core::store::DATA_DIR;

use crate::answers::{pack_list_text, pack_of};
use crate::mcp::{project_root, PACK_TOKENS};

/// Claude Code gives the plugin's setting `pack_with_prompt` to the
/// plugin's hooks in this environment variable.
pub const SWITCH: &str = "CLAUDE_PLUGIN_OPTION_PACK_WITH_PROMPT";

/// Claude Code adds at most this many characters of what a hook prints.
/// A longer text is put into a file instead, which the agent may never
/// read.
pub const MOST_CHARS: usize = 10_000;

/// A long prompt (a pasted log, for example) is read up to here. Its
/// start says what the work is about; the rest would match half the map.
const READ_CHARS: usize = 2_000;

/// The first line of what the agent gets. It says where the list comes
/// from and that it is no limit, and it does not repeat the prompt.
const HEADING: &str = "und: the files and functions on this project's map that match the words of this prompt, most relevant first. The map is read from the code. This is a place to start, not a limit.";

/// `true` when the setting's value turns the list on. Without a value
/// it is off.
pub fn is_on(value: Option<&str>) -> bool {
    matches!(
        value
            .map(|text| text.trim().to_ascii_lowercase())
            .as_deref(),
        Some("true" | "1" | "yes" | "on")
    )
}

/// Reads one hook event from standard input and gives the text to add
/// to the prompt in it, if there is any.
pub fn from_stdin(path: Option<PathBuf>) -> Result<Option<String>> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    for_hook(path, &text)
}

/// The text to add for the hook event in `text`. The project is `path`,
/// else the folder Claude Code names in CLAUDE_PROJECT_DIR, else the
/// folder the event itself names.
pub fn for_hook(path: Option<PathBuf>, text: &str) -> Result<Option<String>> {
    let hook: Value = serde_json::from_str(text).context("the event is not valid JSON. The agent's hook should send one JSON object on standard input.")?;
    let Some(prompt) = hook.get("prompt").and_then(Value::as_str) else {
        return Ok(None);
    };
    let project_dir = std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from);
    let Some(root) = crate::trail::event_root(path, project_dir, &hook)? else {
        return Ok(None);
    };
    for_prompt(&root, prompt)
}

/// The text to add to `prompt` in the project in `root`. `None` when
/// nothing on the map matches a word of the prompt: then nothing is
/// added.
pub fn for_prompt(root: &Path, prompt: &str) -> Result<Option<String>> {
    let prompt = prompt.trim();
    // A slash command is not a task in plain words.
    if prompt.is_empty() || prompt.starts_with('/') {
        return Ok(None);
    }
    // und does not make its folder in a project just because an agent
    // works there.
    let has_cached_map = und_core::und_folder::cache_map_path_for(root)
        .ok()
        .flatten()
        .is_some_and(|path| path.is_file());
    if !root.join(DATA_DIR).is_dir() && !has_cached_map {
        return Ok(None);
    }
    let start: String = prompt.chars().take(READ_CHARS).collect();
    let mut pack = pack_of(&project_root(root)?, &start, None)?;
    // Pinned files are listed whatever the words are. Without one
    // matching word the prompt is not about the code ("thanks").
    if pack.files.is_empty() || pack.unmatched.len() >= pack.words.len() {
        return Ok(None);
    }
    // The ordinary words of a sentence match nothing. Naming them all
    // would only make the text longer.
    pack.unmatched.clear();
    Ok(Some(cut(
        pack_list_text(&pack, HEADING, PACK_TOKENS),
        MOST_CHARS,
    )))
}

/// `text`, cut after a whole line so that it has at most `most`
/// characters.
fn cut(text: String, most: usize) -> String {
    if text.chars().count() <= most {
        return text;
    }
    let mut kept = String::new();
    let mut count = 0;
    for line in text.split_inclusive('\n') {
        count += line.chars().count();
        if count > most {
            break;
        }
        kept.push_str(line);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::project;

    #[test]
    fn it_is_off_until_the_setting_says_on() {
        for on in ["true", "True", "1", "yes", "on", " true\n"] {
            assert!(is_on(Some(on)), "{on}");
        }
        for off in ["false", "0", "", "no", "off"] {
            assert!(!is_on(Some(off)), "{off}");
        }
        assert!(!is_on(None));
    }

    #[test]
    fn a_prompt_about_the_code_gets_the_list() {
        let root = project("prompt-list");
        std::fs::create_dir_all(root.join(DATA_DIR)).unwrap();
        let event = serde_json::json!({
            "hook_event_name": "UserPromptSubmit",
            "prompt": "Why does the circle shape give a wrong area?",
        })
        .to_string();
        let text = for_hook(Some(root.clone()), &event)
            .unwrap()
            .expect("words of the prompt are on the map");
        assert!(text.starts_with("und: "), "{text}");
        assert!(text.contains("src/lib/shapes.ts"), "{text}");
        assert!(text.chars().count() <= MOST_CHARS);
        // Neither the prompt nor its ordinary words are sent back.
        assert!(!text.contains("wrong area"), "{text}");
        assert!(!text.contains("No name, path or comment"), "{text}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_prompt_with_no_match_adds_nothing() {
        let root = project("prompt-nothing");
        // und was never used on this project: nothing, and no folder.
        assert_eq!(for_prompt(&root, "the circle shape").unwrap(), None);
        assert!(!root.join(DATA_DIR).exists());

        std::fs::create_dir_all(root.join(DATA_DIR)).unwrap();
        assert_eq!(for_prompt(&root, "thanks, zebra quokka").unwrap(), None);
        assert_eq!(for_prompt(&root, "/review the shapes").unwrap(), None);
        assert_eq!(for_prompt(&root, "   ").unwrap(), None);
        // An event without a prompt.
        assert_eq!(for_hook(Some(root.clone()), "{}").unwrap(), None);

        // A pinned file alone does not make a prompt one about the code.
        crate::pins::add(&root, &["src/store.ts".to_string()], None).unwrap();
        assert_eq!(for_prompt(&root, "thanks, zebra quokka").unwrap(), None);
        let text = for_prompt(&root, "the circle shape").unwrap().unwrap();
        assert!(text.contains("you pinned it"), "{text}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_text_that_is_too_long_is_cut_after_a_whole_line() {
        assert_eq!(cut("one\ntwo\nthree\n".to_string(), 9), "one\ntwo\n");
        assert_eq!(cut("one\ntwo\n".to_string(), 8), "one\ntwo\n");
        assert_eq!(cut("a line that is too long\n".to_string(), 5), "");
    }
}
