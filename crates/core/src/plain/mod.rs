//! Deterministic zero-token plain-English roles, inline code glosses,
//! shared beginner vocabulary, and label/path formatting.
//!
//! Works instantaneously on every scanned project without calling an AI model.
//! Whenever optional AI enrichment (`Node::summary`, `GroupName`) is present,
//! the richer AI text automatically takes precedence.

use crate::model::{EdgeKind, NodeKind};

mod gloss;
mod labels;
mod roles;

pub use gloss::{line_glosses, GlossKind, LineGloss};
pub use labels::{
    disambiguate_file_names, disambiguate_labels, disambiguate_labels_with_hints,
    middle_truncate_path, truncate_ellipsis,
};
pub use roles::{
    humanize_words, plain_role_for_file, plain_role_for_file_with_override, plain_summary_for_file,
    plain_summary_for_file_in_graph,
};

/// Generic folder names that do not add useful context to an `index` or `mod`
/// file or when disambiguating colliding display labels.
pub(super) const GENERIC_FOLDERS: &[&str] =
    &["", ".", "src", "lib", "app", "pkg", "crates", "packages"];

/// Shared beginner vocabulary mapping technical jargon to plain English.
const GLOSSARY: &[(&str, &str)] = &[
    ("ast", "code structure"),
    ("blast radius", "what else uses this"),
    ("caller", "file that uses this"),
    ("callee", "file this uses"),
    ("class", "blueprint"),
    ("component", "screen piece"),
    ("config", "settings"),
    ("dependency", "used file"),
    ("dependent", "file that uses this"),
    ("diff", "changes"),
    ("endpoint", "server address"),
    ("entrypoint", "starting file"),
    ("entry point", "starting file"),
    ("enum", "choice list"),
    ("exact", "proven"),
    ("handler", "answer function"),
    ("hunk", "changed section"),
    ("inferred", "likely"),
    ("interface", "contract"),
    ("method", "action"),
    ("module", "folder"),
    ("route", "server address"),
    ("struct", "data shape"),
    ("symbol", "code piece"),
    ("trait", "contract"),
    ("type", "data shape"),
    ("unlinked", "not connected"),
];

/// Shared beginner-friendly verb for a graph edge kind.
pub fn plain_edge_label(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Contains => "holds",
        EdgeKind::Imports => "loads",
        EdgeKind::Calls => "uses",
        EdgeKind::Renders => "shows",
        EdgeKind::Inherits => "builds on",
        EdgeKind::Implements => "follows",
        EdgeKind::TestedBy => "checked by",
        EdgeKind::Requests => "asks server",
        EdgeKind::Reads => "reads",
        EdgeKind::Writes => "changes",
    }
}

/// Shared beginner-friendly label for a node kind and optional subkind.
pub fn plain_node_kind(kind: NodeKind, subkind: Option<&str>) -> &'static str {
    match (kind, subkind) {
        (NodeKind::Module, _) => "Folder",
        (NodeKind::File, _) => "Code file",
        (NodeKind::Document, _) => "Guide",
        (NodeKind::Config, _) => "Settings",
        (NodeKind::Function, Some("method")) => "Action",
        (NodeKind::Function, _) => "Function",
        (NodeKind::Class, Some("interface")) => "Contract",
        (NodeKind::Class, Some("type")) => "Data shape",
        (NodeKind::Class, Some("enum")) => "Choice list",
        (NodeKind::Class, _) => "Blueprint",
        (NodeKind::Data, _) => "Stored data",
    }
}

/// Look up a plain-English beginner replacement for a technical term.
pub fn plain_term(jargon: &str) -> Option<&'static str> {
    let lower = jargon.trim().to_ascii_lowercase();
    GLOSSARY
        .iter()
        .find(|(key, _)| *key == lower)
        .map(|(_, plain)| *plain)
}

/// Return the beginner-friendly replacement for `jargon`, or `jargon` unchanged.
pub fn plain_term_or(jargon: &str) -> &str {
    plain_term(jargon).unwrap_or(jargon)
}

/// Complete shared glossary table of `(jargon, plain_english)` pairs.
pub fn glossary() -> &'static [(&'static str, &'static str)] {
    GLOSSARY
}

/// Shared unit-test fixture helper: builds a `GraphIndex` from in-memory
/// `(path, source)` pairs using real classification, extraction, and resolution.
#[cfg(test)]
pub(crate) fn test_index(sources: &[(&str, &str)]) -> crate::view::GraphIndex {
    use crate::extract::{count_lines, extract};
    use crate::lang::{classify, FileClass};
    use crate::resolve::{build_graph, ProjectFile};

    let files: Vec<ProjectFile> = sources
        .iter()
        .map(|(path, src)| {
            let class = classify(path).unwrap();
            let facts = match class {
                FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                _ => None,
            };
            ProjectFile {
                path: (*path).to_string(),
                class,
                facts,
                loc: Some(count_lines(src)),
            }
        })
        .collect();
    crate::view::GraphIndex::new(build_graph(std::path::Path::new("/none"), &files).graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beginner_vocabulary_helper_maps_jargon_consistently() {
        assert_eq!(plain_edge_label(EdgeKind::Imports), "loads");
        assert_eq!(plain_edge_label(EdgeKind::Renders), "shows");
        assert_eq!(plain_edge_label(EdgeKind::Requests), "asks server");
        assert_eq!(
            plain_node_kind(NodeKind::Class, Some("interface")),
            "Contract"
        );
        assert_eq!(plain_term("entrypoint"), Some("starting file"));
        assert_eq!(plain_term("blast radius"), Some("what else uses this"));
        assert_eq!(plain_term_or("unknown_word"), "unknown_word");
        assert!(!glossary().is_empty());
    }
}
