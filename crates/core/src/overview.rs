//! The first page someone sees: what the project is, its parts, and
//! where each of its programs starts. It answers "what is this, and where
//! do I begin?" before the map shows any box.

use serde::Serialize;

use crate::layout_stack::with_commas;
use crate::lights::{Mark, Piece};
use crate::manifest::{first_sentence, is_readme};
use crate::model::NodeKind;
use crate::parts::PartKind;
use crate::view::GraphIndex;
use crate::voice::Voice;

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    /// What the project is, in its own words: the first paragraph of the
    /// README in its top folder.
    pub about: Option<String>,
    /// The file `about` was read from, like `README.md`.
    pub about_from: Option<String>,
    /// One sentence built from the parts: "It holds a web app made with
    /// React and a server made with FastAPI."
    pub summary: String,
    /// Every file of the map, split explicitly into code files and non-code files.
    pub files: usize,
    pub code_files: usize,
    pub other_files: usize,
    /// The programs first, then the tests, settings and documents.
    pub parts: Vec<OverviewPart>,
    /// Where each program starts, in the order of `parts`.
    pub starts: Vec<OverviewStart>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewPart {
    /// The id of the part's view, like `layer:web-app`.
    pub id: String,
    pub name: String,
    /// The first sentence of its description.
    pub line: String,
    /// The folder that holds most of its files, ending in `/`. Empty when
    /// its files are spread over the project.
    pub folder: String,
    pub files: usize,
    /// Source code files in this part (`NodeKind::File`), also the ones
    /// in a language whose structure is not read yet (like shell, HTML or
    /// CSS). Counted the same way as `ScanReport::code_files`.
    pub code_files: usize,
    /// Non-code files in this part (documents and config files).
    pub other_files: usize,
    /// `true` for a program or library, `false` for the tests, settings,
    /// documents, scripts and extras beside them.
    pub program: bool,
    /// `true` when an AI wrote its name and description.
    pub named_by_ai: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewStart {
    /// The file's id, which is its path.
    pub id: String,
    pub name: String,
    /// The name of its part, like "Server".
    pub part: String,
    /// The view of the map that shows the file.
    pub view: String,
    /// What the file says about itself, in one sentence, if it says so.
    pub about: Option<String>,
}

/// "1 file", "1,122 files"
fn count(number: usize, one: &str) -> String {
    let more = if number == 1 { "" } else { "s" };
    format!("{} {one}{more}", with_commas(number))
}

/// How many files were read, and how many of them are code, as the
/// desktop app says it: "278 files in all, 252 of them code and 26
/// documents or settings". Every screen that names these numbers takes
/// the words from here, so "files" is always every file and "code" is
/// always the code.
pub fn files_line(code_files: usize, other_files: usize) -> String {
    let all = count(code_files + other_files, "file");
    match (code_files, other_files) {
        (0, 0) => all,
        (1, 0) => "1 file in all, and it's code".to_string(),
        (_, 0) => format!("{all} in all, all of them code"),
        (0, _) => format!("{all} in all, all of them documents or settings"),
        (_, 1) => format!(
            "{all} in all, {} of them code and 1 document or settings file",
            with_commas(code_files)
        ),
        _ => format!(
            "{all} in all, {} of them code and {} documents or settings",
            with_commas(code_files),
            with_commas(other_files)
        ),
    }
}

impl Overview {
    /// `files_line` for the whole project.
    pub fn files_line(&self) -> String {
        files_line(self.code_files, self.other_files)
    }
}

impl GraphIndex {
    /// The project's first page.
    pub fn overview(&self) -> Overview {
        let parts: Vec<OverviewPart> = self
            .parts
            .iter()
            .map(|part| {
                let members = self.files_in_layer(part);
                let files = members.len();
                let code_files = members
                    .iter()
                    .filter(|&&idx| self.nodes[idx].kind == NodeKind::File)
                    .count();
                let other_files = files.saturating_sub(code_files);
                OverviewPart {
                    id: format!("layer:{}", part.id),
                    name: part.name.clone(),
                    line: first_sentence(&part.description).to_string(),
                    folder: part.folder.clone(),
                    files,
                    code_files,
                    other_files,
                    program: part.kind.is_program(),
                    named_by_ai: part.named_by_ai,
                }
            })
            .filter(|part| part.files > 0)
            .collect();

        let starts = self
            .program_entry_files()
            .into_iter()
            .filter_map(|file| {
                let part = self.layer_of(file)?;
                let node = &self.nodes[file];
                Some(OverviewStart {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    part: part.name.clone(),
                    view: self.home_view_of(file),
                    about: node
                        .doc
                        .as_deref()
                        .or(node.summary.as_deref())
                        .map(|text| first_sentence(text).to_string()),
                })
            })
            .collect();

        let readme = self.nodes.iter().find(|node| {
            node.kind == NodeKind::Document && !node.id.contains('/') && is_readme(&node.id)
        });
        let about = self.readmes.get("").cloned();
        let files: usize = parts.iter().map(|part| part.files).sum();
        let code_files: usize = parts.iter().map(|part| part.code_files).sum();
        let other_files: usize = parts.iter().map(|part| part.other_files).sum();
        Overview {
            about_from: about.as_ref().and(readme.map(|node| node.id.clone())),
            about,
            summary: self.summary(),
            files,
            code_files,
            other_files,
            parts,
            starts,
        }
    }

    /// "It holds a web app made with React, a server made with FastAPI and
    /// machine-learning code made with PyTorch."
    pub(crate) fn summary(&self) -> String {
        self.summary_in(Voice::Written)
    }

    /// `summary` in the given voice: "it has a web app made with React
    /// and a server made with FastAPI" for the desktop app.
    pub fn summary_in(&self, voice: Voice) -> String {
        self.summary_pieces(voice)
            .into_iter()
            .map(|piece| piece.text)
            .collect()
    }

    /// `summary_in` in pieces, so a screen can color the name of each
    /// kind of program and the names of what it is made with. The texts of
    /// the pieces make up the sentence exactly.
    pub fn summary_pieces(&self, voice: Voice) -> Vec<Piece> {
        let programs: Vec<Vec<Piece>> = self
            .parts
            .iter()
            .filter(|part| part.kind.is_program())
            .map(|part| {
                let mut pieces = match part.kind {
                    PartKind::PhoneApp => with_kind("a ", "phone app", part.kind),
                    PartKind::DesktopApp => with_kind("a ", "desktop app", part.kind),
                    PartKind::WebApp => with_kind("a ", "web app", part.kind),
                    PartKind::Server => with_kind("a ", "server", part.kind),
                    PartKind::CommandLine => with_kind("a ", "command-line tool", part.kind),
                    PartKind::MachineLearning => with_kind("", "machine-learning code", part.kind),
                    PartKind::Library => with_kind("a ", "library", part.kind),
                    _ => vec![Piece::plain(format!("code in {}", part.folder))],
                };
                if let Some(name) = part.made_with {
                    pieces.push(Piece::plain(" made with "));
                    pieces.push(Piece::new(name, Mark::Code));
                }
                pieces
            })
            .collect();
        let (nothing, lead) = match voice {
            Voice::Written => (
                "It holds no code that und reads, only documents and settings.",
                "It holds ",
            ),
            Voice::Spoken => (
                "there's no code here that und can read, only documents and settings",
                "it has ",
            ),
        };
        if programs.is_empty() {
            return vec![Piece::plain(nothing)];
        }
        let mut pieces = vec![Piece::plain(lead)];
        let last = programs.len() - 1;
        for (number, program) in programs.into_iter().enumerate() {
            match number {
                0 => {}
                n if n == last => pieces.push(Piece::plain(" and ")),
                _ => pieces.push(Piece::plain(", ")),
            }
            pieces.extend(program);
        }
        if voice == Voice::Written {
            pieces.push(Piece::plain("."));
        }
        pieces
    }
}

/// "a " + "web app" marked as the part's kind.
fn with_kind(before: &str, kind_name: &str, kind: PartKind) -> Vec<Piece> {
    let mut pieces = Vec::new();
    if !before.is_empty() {
        pieces.push(Piece::plain(before));
    }
    pieces.push(Piece::new(kind_name, Mark::Part(kind)));
    pieces
}

#[cfg(test)]
mod tests {
    use super::files_line;

    #[test]
    fn the_count_of_files_names_the_code_and_the_rest_once() {
        assert_eq!(
            files_line(252, 26),
            "278 files in all, 252 of them code and 26 documents or settings"
        );
        assert_eq!(
            files_line(1_100, 1),
            "1,101 files in all, 1,100 of them code and 1 document or settings file"
        );
        assert_eq!(
            files_line(0, 3),
            "3 files in all, all of them documents or settings"
        );
        // Nothing but code: there is no rest to name.
        assert_eq!(files_line(40, 0), "40 files in all, all of them code");
        assert_eq!(files_line(1, 0), "1 file in all, and it's code");
        assert_eq!(files_line(0, 0), "0 files");
    }
}
