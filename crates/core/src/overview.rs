//! The first page someone sees: what the project is, its parts, and
//! where each of its programs starts. It answers "what is this, and where
//! do I begin?" before the map shows any box.

use serde::Serialize;

use crate::layout_stack::with_commas;
use crate::lights::{Mark, Piece};
use crate::manifest::{first_sentence, is_readme};
use crate::model::NodeKind;
use crate::parts::{Part, PartKind};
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
        if self.parts.is_empty() {
            let empty = match voice {
                Voice::Written => "This folder holds no files that und reads.",
                Voice::Spoken => "there are no files here that und can read",
            };
            return vec![Piece::plain(empty)];
        }
        let programs = program_pieces(&self.parts);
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

/// Up to this many folders of code of no known kind are named one by one;
/// more are counted.
const CODE_FOLDERS_NAMED: usize = 3;

/// The programs among `parts`, each as the words of the summary.
/// Parts of the same kind, made with the same thing, are said once with
/// their number: a monorepo can hold dozens of them. Code that is no known
/// kind of program is said once for all its folders.
fn program_pieces(parts: &[Part]) -> Vec<Vec<Piece>> {
    let mut kinds: Vec<(PartKind, Option<&'static str>, usize)> = Vec::new();
    let mut code_folders: Vec<&str> = Vec::new();
    let mut code_at = None;
    for part in parts.iter().filter(|part| part.kind.is_program()) {
        if kind_words(part.kind).is_none() {
            code_at.get_or_insert(kinds.len());
            code_folders.push(&part.folder);
            continue;
        }
        match kinds
            .iter_mut()
            .find(|(kind, made_with, _)| *kind == part.kind && *made_with == part.made_with)
        {
            Some((_, _, count)) => *count += 1,
            None => kinds.push((part.kind, part.made_with, 1)),
        }
    }
    let mut programs: Vec<Vec<Piece>> = kinds
        .into_iter()
        .map(|(kind, made_with, count)| {
            let (one, many) = kind_words(kind).unwrap_or(("", ""));
            let mut pieces = match (kind, count) {
                (PartKind::MachineLearning, _) => with_kind("", one, kind),
                (_, 1) => with_kind("a ", one, kind),
                (_, n) => with_kind(&format!("{n} "), many, kind),
            };
            if let Some(name) = made_with {
                pieces.push(Piece::plain(" made with "));
                pieces.push(Piece::new(name, Mark::Code));
            }
            pieces
        })
        .collect();
    if let Some(at) = code_at {
        let named = |folder: &str| match folder {
            "" => "top-level code".to_string(),
            folder => format!("code in {folder}"),
        };
        let texts = if code_folders.len() > CODE_FOLDERS_NAMED {
            vec![format!("code in {} folders", code_folders.len())]
        } else {
            code_folders.into_iter().map(named).collect()
        };
        programs.splice(
            at..at,
            texts.into_iter().map(|text| vec![Piece::plain(text)]),
        );
    }
    programs
}

/// The words for one part of `kind` and for several, `None` for code
/// that is no known kind of program.
fn kind_words(kind: PartKind) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        PartKind::PhoneApp => ("phone app", "phone apps"),
        PartKind::DesktopApp => ("desktop app", "desktop apps"),
        PartKind::WebApp => ("web app", "web apps"),
        PartKind::Server => ("server", "servers"),
        PartKind::CommandLine => ("command-line tool", "command-line tools"),
        PartKind::MachineLearning => ("machine-learning code", "machine-learning code"),
        PartKind::Notebook => ("notebook", "notebooks"),
        PartKind::Library => ("library", "libraries"),
        _ => return None,
    })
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
    use super::{files_line, program_pieces};
    use crate::parts::{Part, PartKind};

    fn part(kind: PartKind, folder: &str, made_with: Option<&'static str>) -> Part {
        Part {
            id: folder.to_string(),
            name: folder.to_string(),
            description: String::new(),
            kind,
            folder: folder.to_string(),
            made_with,
            manifest: None,
            named_by_ai: false,
        }
    }

    fn said(parts: &[Part]) -> Vec<String> {
        program_pieces(parts)
            .into_iter()
            .map(|pieces| pieces.into_iter().map(|piece| piece.text).collect())
            .collect()
    }

    #[test]
    fn parts_of_one_kind_are_said_once_with_their_number() {
        let mut parts = vec![part(PartKind::DesktopApp, "devtools/", Some("Electron"))];
        for n in 0..25 {
            parts.push(part(PartKind::WebApp, &format!("web{n}/"), Some("React")));
        }
        parts.push(part(PartKind::WebApp, "plain/", None));
        for n in 0..39 {
            parts.push(part(PartKind::Library, &format!("lib{n}/"), None));
        }
        parts.push(part(PartKind::Tests, "tests/", None));
        assert_eq!(
            said(&parts),
            [
                "a desktop app made with Electron",
                "25 web apps made with React",
                "a web app",
                "39 libraries",
            ]
        );
    }

    #[test]
    fn code_of_no_known_kind_is_said_once_and_never_with_an_empty_folder() {
        let top = part(PartKind::Code, "", None);
        assert_eq!(said(std::slice::from_ref(&top)), ["top-level code"]);
        let api = part(PartKind::Code, "api/", None);
        let server = part(PartKind::Server, "api/", Some("Flask"));
        assert_eq!(
            said(&[server.clone(), api.clone()]),
            ["a server made with Flask", "code in api/"]
        );
        let cmd = part(PartKind::Code, "cmd/", None);
        let library = part(PartKind::Library, "evals/", None);
        assert_eq!(
            said(&[library.clone(), top.clone(), cmd.clone()]),
            ["a library", "top-level code", "code in cmd/"]
        );
        let pkg = part(PartKind::Code, "pkg/", None);
        assert_eq!(
            said(&[library, top, cmd, api, pkg]),
            ["a library", "code in 4 folders"]
        );
    }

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

    #[test]
    fn an_empty_folder_does_not_claim_to_hold_documents_and_settings() {
        use crate::voice::Voice;
        let empty = crate::view::GraphIndex::new(crate::model::Graph::default());
        assert_eq!(
            empty.summary_in(Voice::Written),
            "This folder holds no files that und reads."
        );
        assert_eq!(
            empty.summary_in(Voice::Spoken),
            "there are no files here that und can read"
        );
        let tour = empty.tour(None);
        assert!(!tour.steps[0].text.contains("documents and settings"));

        // A folder with docs/config still says "only documents and settings".
        let mut graph = crate::model::Graph::default();
        graph.nodes.push(crate::model::Node {
            id: "README.md".to_string(),
            kind: crate::model::NodeKind::Document,
            subkind: None,
            name: "README.md".to_string(),
            path: Some("README.md".to_string()),
            start_line: None,
            end_line: None,
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: Some(2),
            body_hash: None,
        });
        let docs_only = crate::view::GraphIndex::new(graph);
        assert_eq!(
            docs_only.summary_in(Voice::Written),
            "It holds no code that und reads, only documents and settings."
        );
    }
}
