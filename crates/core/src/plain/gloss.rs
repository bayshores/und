//! Concise inline plain-English glosses attached to source lines.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::{EdgeKind, NodeKind};
use crate::view::GraphIndex;

/// Category of an inline code gloss shown beside a highlighted source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GlossKind {
    Request,
    Render,
    Call,
    Inherit,
    Import,
    Define,
}

/// A concise 2-to-4-word plain-English gloss attached to one source line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineGloss {
    /// 1-based line number in the file.
    pub line: u32,
    /// Concise plain-English phrase, e.g. `loads from api.ts` or `uses Dock`.
    pub text: String,
    /// Optional graph node id this line links to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    pub kind: GlossKind,
}

/// Derive concise 2-to-4-word inline plain-English glosses for lines of `file_idx`.
pub fn line_glosses(index: &GraphIndex, file_idx: usize, source: &str) -> Vec<LineGloss> {
    if file_idx >= index.nodes().len() {
        return Vec::new();
    }
    let max_line = if source.is_empty() {
        u32::MAX
    } else {
        source.lines().count() as u32
    };

    // line -> (priority, LineGloss). Lower priority number wins.
    let mut by_line: BTreeMap<u32, (u8, LineGloss)> = BTreeMap::new();
    let mut offer = |line: u32, priority: u8, gloss: LineGloss| {
        if line == 0 || line > max_line {
            return;
        }
        match by_line.get(&line) {
            Some((prev, _)) if *prev <= priority => {}
            _ => {
                by_line.insert(line, (priority, gloss));
            }
        }
    };

    let nodes = index.nodes();
    let edges = index.edges();
    let edge_ends = index.edge_ends();

    // 1. Outgoing proven/inferred graph edges from this file and its symbols.
    for node_idx in index.subtree_nodes(file_idx) {
        for &edge_idx in &index.out_edges[node_idx] {
            let edge = &edges[edge_idx];
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            let Some(line) = edge.line else {
                continue;
            };
            let dst = edge_ends[edge_idx].1;
            let dst_node = &nodes[dst];
            let (priority, kind, text) = match edge.kind {
                EdgeKind::Requests => (0, GlossKind::Request, format!("asks {}", dst_node.name)),
                EdgeKind::Renders => (1, GlossKind::Render, format!("shows {}", dst_node.name)),
                EdgeKind::Calls => (2, GlossKind::Call, format!("uses {}", dst_node.name)),
                EdgeKind::Inherits => (
                    3,
                    GlossKind::Inherit,
                    format!("builds on {}", dst_node.name),
                ),
                EdgeKind::Implements => {
                    (3, GlossKind::Inherit, format!("follows {}", dst_node.name))
                }
                EdgeKind::Imports => (
                    4,
                    GlossKind::Import,
                    format!("loads from {}", dst_node.name),
                ),
                // Data is not shown yet; `GraphIndex` holds it apart.
                EdgeKind::Contains | EdgeKind::TestedBy | EdgeKind::Reads | EdgeKind::Writes => {
                    continue
                }
            };
            offer(
                line,
                priority,
                LineGloss {
                    line,
                    text,
                    target_id: Some(dst_node.id.clone()),
                    kind,
                },
            );
        }
    }

    // 2. Top-level definitions inside this file.
    for &child_idx in &index.children[file_idx] {
        let child = &nodes[child_idx];
        let Some(line) = child.start_line else {
            continue;
        };
        let text = if child.name == "main" {
            "the program starts here".to_string()
        } else if child.exported
            && child.kind == NodeKind::Function
            && child.name.starts_with(|c: char| c.is_uppercase())
        {
            format!("makes {}", child.name)
        } else {
            format!("here's {}", child.name)
        };
        offer(
            line,
            5,
            LineGloss {
                line,
                text,
                target_id: Some(child.id.clone()),
                kind: GlossKind::Define,
            },
        );
    }

    // 3. Fallback for external library imports visible in `source` with no graph edge.
    if !source.is_empty() {
        for (idx, raw_line) in source.lines().enumerate() {
            let line = idx as u32 + 1;
            if let Some(pkg) = external_import_name(raw_line) {
                offer(
                    line,
                    6,
                    LineGloss {
                        line,
                        text: format!("loads {pkg}"),
                        target_id: None,
                        kind: GlossKind::Import,
                    },
                );
            }
        }
    }

    by_line.into_values().map(|(_, gloss)| gloss).collect()
}

/// Extract a short package name from a plain import line when no internal
/// project edge matched that line.
fn external_import_name(raw_line: &str) -> Option<String> {
    let line = raw_line.trim();
    // JS/TS: `import ... from "react"` or Python: `import os` / `import pandas as pd`
    if let Some(rest) = line.strip_prefix("import ") {
        if let Some((_, after_from)) = rest.split_once(" from ") {
            let quoted = after_from.trim().trim_end_matches(';').trim();
            let pkg = quoted.trim_matches(|c| c == '"' || c == '\'');
            if !pkg.is_empty() && !pkg.starts_with('.') {
                return Some(pkg.to_string());
            }
            return None;
        }
        // Python bare import: `import os`, `import pandas as pd`, `import urllib.request`
        let token = rest
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .next()
            .unwrap_or("")
            .trim();
        let pkg = token.split('.').next().unwrap_or("");
        if !pkg.is_empty()
            && !matches!(pkg, "type")
            && pkg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Some(pkg.to_string());
        }
    }
    // Rust: `use serde::Serialize;`
    if let Some(rest) = line.strip_prefix("use ") {
        let head = rest.split("::").next()?.trim().trim_end_matches(';');
        if !head.is_empty() && !matches!(head, "crate" | "self" | "super") {
            return Some(head.to_string());
        }
    }
    // Python: `from fastapi import FastAPI`
    if let Some(rest) = line.strip_prefix("from ") {
        let pkg = rest.split_whitespace().next()?;
        if !pkg.is_empty() && !pkg.starts_with('.') {
            return Some(pkg.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_inline_line_glosses_from_real_graph_edges() {
        let sources = [
            (
                "src/api.ts",
                "export function fetchQuiz() { return []; }\n",
            ),
            (
                "src/Dock.tsx",
                "export function Dock() { return null; }\n",
            ),
            (
                "src/RehearsePanel.tsx",
                "import { fetchQuiz } from './api';\nimport { Dock } from './Dock';\nexport function RehearsePanel() {\n  fetchQuiz();\n  return <Dock />;\n}\n",
            ),
        ];
        let index = super::super::test_index(&sources);
        let file_idx = index.node_index("src/RehearsePanel.tsx").unwrap();
        let glosses = line_glosses(&index, file_idx, sources[2].1);

        let by_line: BTreeMap<u32, &str> =
            glosses.iter().map(|g| (g.line, g.text.as_str())).collect();
        assert_eq!(by_line.get(&1).copied(), Some("loads from api.ts"));
        assert_eq!(by_line.get(&2).copied(), Some("loads from Dock.tsx"));
        assert_eq!(by_line.get(&3).copied(), Some("makes RehearsePanel"));
        assert_eq!(by_line.get(&4).copied(), Some("uses fetchQuiz"));
        assert_eq!(by_line.get(&5).copied(), Some("shows Dock"));
    }

    #[test]
    fn extracts_python_rust_and_js_external_imports() {
        assert_eq!(external_import_name("import os"), Some("os".to_string()));
        assert_eq!(
            external_import_name("import pandas as pd"),
            Some("pandas".to_string())
        );
        assert_eq!(
            external_import_name("import urllib.request"),
            Some("urllib".to_string())
        );
        assert_eq!(
            external_import_name("from fastapi import FastAPI"),
            Some("fastapi".to_string())
        );
        assert_eq!(
            external_import_name("use serde::Serialize;"),
            Some("serde".to_string())
        );
        assert_eq!(external_import_name("import { x } from './local';"), None);
    }
}
