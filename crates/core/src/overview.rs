//! The first page someone sees: what the project is, its parts, and
//! where each of its programs starts. It answers "what is this, and where
//! do I begin?" before the map shows any box.

use serde::Serialize;

use crate::manifest::{first_sentence, is_readme};
use crate::model::NodeKind;
use crate::parts::{Part, PartKind};
use crate::view::GraphIndex;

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
    /// Every file of the map, and the files of code among them.
    pub files: usize,
    pub code_files: usize,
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

impl GraphIndex {
    /// The project's first page.
    pub fn overview(&self) -> Overview {
        let files_of = |part: &Part| self.files_in_layer(part).len();
        let parts: Vec<OverviewPart> = self
            .parts
            .iter()
            .map(|part| OverviewPart {
                id: format!("layer:{}", part.id),
                name: part.name.clone(),
                line: first_sentence(&part.description).to_string(),
                folder: part.folder.clone(),
                files: files_of(part),
                program: part.kind.is_program(),
                named_by_ai: part.named_by_ai,
            })
            .filter(|part| part.files > 0)
            .collect();

        let starts = self
            .entry_files()
            .iter()
            .filter_map(|&file| {
                let part = self.layer_of(file)?;
                if !part.kind.is_program() {
                    return None;
                }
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
        Overview {
            about_from: about.as_ref().and(readme.map(|node| node.id.clone())),
            about,
            summary: self.summary(),
            files: parts.iter().map(|part| part.files).sum(),
            code_files: self.languages().values().sum(),
            parts,
            starts,
        }
    }

    /// "It holds a web app made with React, a server made with FastAPI and
    /// machine-learning code made with PyTorch."
    pub(crate) fn summary(&self) -> String {
        let programs: Vec<String> = self
            .parts
            .iter()
            .filter(|part| part.kind.is_program())
            .map(|part| {
                let what = match part.kind {
                    PartKind::PhoneApp => "a phone app".to_string(),
                    PartKind::DesktopApp => "a desktop app".to_string(),
                    PartKind::WebApp => "a web app".to_string(),
                    PartKind::Server => "a server".to_string(),
                    PartKind::CommandLine => "a command-line tool".to_string(),
                    PartKind::MachineLearning => "machine-learning code".to_string(),
                    PartKind::Library => "a library".to_string(),
                    _ => format!("code in {}", part.folder),
                };
                match part.made_with {
                    Some(name) => format!("{what} made with {name}"),
                    None => what,
                }
            })
            .collect();
        match programs.as_slice() {
            [] => "It holds no code that ünd reads, only documents and settings.".to_string(),
            [one] => format!("It holds {one}."),
            [first @ .., last] => format!("It holds {} and {last}.", first.join(", ")),
        }
    }
}
