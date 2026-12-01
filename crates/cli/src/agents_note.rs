//! `und agents-note`: a short note for the project's agent instructions
//! file (`AGENTS.md` or `CLAUDE.md`), so a coding agent knows that und's map
//! exists and how to ask it. The note is only written when the user asks
//! for it with `--write`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const START: &str = "<!-- und: start -->";
const END: &str = "<!-- und: end -->";

/// The note, between two markers, so it is found again and never added twice.
pub fn note() -> String {
    format!(
        "{START}
## Map of this project (und)

und keeps an exact map of this project, read from its code: every file,
function and class, and every call and import between them. Before you read
files to find where something is, what uses it or what a change affects,
ask the map: the und tools (`pack`, `about`, `find_definition`, `callers`,
`callees`, `imports`, `importers`, `changes`) or the commands
`und pack \"<task>\"`, `und query about <name>` and `und diff`. Start a task
with `pack`: it lists the files that matter for it. A link marked `likely`
was matched by name only.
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

/// Whether `file` already holds the note.
pub fn has_note(file: &Path) -> bool {
    std::fs::read_to_string(file)
        .map(|text| text.contains(START))
        .unwrap_or(false)
}

/// Adds the note at the end of `file`, once.
pub fn write(file: &Path) -> Result<Outcome> {
    if !file.exists() {
        std::fs::write(file, note())
            .with_context(|| format!("could not write {}", file.display()))?;
        return Ok(Outcome::Created);
    }
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("could not read {}", file.display()))?;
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
    std::fs::write(file, format!("{text}{gap}{}", note()))
        .with_context(|| format!("could not write {}", file.display()))?;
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
        assert!(!has_note(&file));
        assert_eq!(write(&file).unwrap(), Outcome::Created);
        assert!(has_note(&file));
        std::fs::remove_dir_all(dir).ok();
    }
}
