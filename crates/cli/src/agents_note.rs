//! `und agents-note`: a short note for the project's agent instructions
//! file (`AGENTS.md` or `CLAUDE.md`), so a coding agent knows that und's map
//! exists and how to ask it. The note is only written when the user asks
//! for it with `--write`.

use std::path::{Path, PathBuf};

use anyhow::Result;
use und_core::project_file;

const START: &str = "<!-- und: start -->";
const END: &str = "<!-- und: end -->";

/// The largest instructions file that is read, in bytes. A real one is a
/// few thousand.
const FILE_LIMIT: u64 = 4 << 20;

/// The note, between two markers, so it is found again and never added twice.
pub fn note() -> String {
    format!(
        "{START}
## Map of this project (und)

und keeps an exact map of this project, read from its code: every file,
function and class, and every call and import between them. Before you read
files to find where something is, what uses it or what a change affects,
ask the map: the und tools (`pack`, `about`, `find_definition`, `callers`,
`callees`, `imports`, `importers`, `changes`, `explain_task`,
`explain_answer`, `add_screenshot`) or the commands `und pack \"<task>\"`,
`und query about <name>` and `und changes`. Start a task with `pack`: it
lists the files that matter for it. A link marked `likely` was matched by
name only.
{END}
"
    )
}

/// The file the note goes into: `AGENTS.md` if the project has one (most
/// agents read it, and Claude Code can load it from `CLAUDE.md`), else
/// `CLAUDE.md`, else a new `AGENTS.md`.
pub fn target(root: &Path) -> PathBuf {
    ["AGENTS.md", "CLAUDE.md"]
        .iter()
        .map(|name| root.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| root.join("AGENTS.md"))
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The file already has the note.
    AlreadyThere,
    /// The note was added at the end of an existing file.
    Added,
    /// The file did not exist and was made with the note in it.
    Created,
}

/// Whether `file` already holds the note. A link, or a file that is not a
/// plain file or is too large, is an error that names the file.
pub fn has_note(file: &Path) -> Result<bool> {
    Ok(project_file::read(file, FILE_LIMIT)?.is_some_and(|text| text.contains(START)))
}

/// Adds the note at the end of `file`, once. `file` is never followed when
/// it is a link: that is refused and nothing is written.
pub fn write(file: &Path) -> Result<Outcome> {
    let Some(text) = project_file::read(file, FILE_LIMIT)? else {
        project_file::write(file, &note())?;
        return Ok(Outcome::Created);
    };
    if text.contains(START) {
        return Ok(Outcome::AlreadyThere);
    }
    let gap = if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    project_file::write(file, &format!("{text}{gap}{}", note()))?;
    Ok(Outcome::Added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("und-note-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prefers_agents_md_then_claude_md_then_a_new_agents_md() {
        let dir = folder("target");
        assert_eq!(target(&dir), dir.join("AGENTS.md"));
        std::fs::write(dir.join("CLAUDE.md"), "x").unwrap();
        assert_eq!(target(&dir), dir.join("CLAUDE.md"));
        std::fs::write(dir.join("AGENTS.md"), "x").unwrap();
        assert_eq!(target(&dir), dir.join("AGENTS.md"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn adds_the_note_once_and_keeps_what_was_there() {
        let dir = folder("once");
        let file = dir.join("AGENTS.md");
        std::fs::write(&file, "# Rules\n\nBe kind.").unwrap();
        assert_eq!(write(&file).unwrap(), Outcome::Added);
        assert_eq!(write(&file).unwrap(), Outcome::AlreadyThere);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# Rules\n\nBe kind.\n\n<!-- und: start -->"));
        assert_eq!(text.matches(START).count(), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn makes_the_file_when_the_project_has_none() {
        let dir = folder("none");
        let file = target(&dir);
        assert!(!has_note(&file).unwrap());
        assert_eq!(write(&file).unwrap(), Outcome::Created);
        assert!(has_note(&file).unwrap());
        std::fs::remove_dir_all(dir).ok();
    }
}
