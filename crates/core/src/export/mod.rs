//! Ways to take the map out of the program and share it:
//!
//! - `ua_json`  the `knowledge-graph.json` format of Understand-Anything
//! - `svg`      a picture of the project's parts, for a README
//! - `mermaid`  the same picture as a diagram GitHub draws by itself
//! - `html`     a self-contained interactive map in one offline HTML file
//!
//! Nothing here contains the folder the project lives in on this
//! computer, so an export can be published without showing it.

mod html;
mod svg;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::model::{Confidence, EdgeKind, NodeKind};
use crate::tour::Tour;
use crate::view::{GraphIndex, View, ROOT_VIEW};

/// `2026-11-27T21:05:09Z` for a number of seconds since 1970.
pub fn iso_utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days since 1970 to a calendar date (the proleptic Gregorian
    // calendar; algorithm by Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

pub(crate) fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Text made safe to put inside SVG or HTML.
pub(crate) fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// "1 file", "3 files"
pub(crate) fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The top view, and for each of its layers the names of its most
/// connected files (the ones worth naming in a small picture).
pub(crate) struct Overview {
    pub(crate) view: View,
    pub(crate) key_files: BTreeMap<String, Vec<String>>,
    pub(crate) files: usize,
}

impl GraphIndex {
    pub(crate) fn top_picture(&self, files_per_layer: usize) -> Overview {
        let view = self.view(ROOT_VIEW).expect("the top view always exists");
        let (used_by, uses) = self.file_links();
        let links = |file: usize| {
            used_by.get(&file).map_or(0, BTreeSet::len) + uses.get(&file).map_or(0, BTreeSet::len)
        };
        // Many projects have several files with one name (`mod.rs`,
        // `index.ts`). Those are shown with their folder: `resolve/mod.rs`.
        let mut name_count: BTreeMap<&str, usize> = BTreeMap::new();
        for node in self
            .nodes
            .iter()
            .filter(|node| node.path.is_some() && !node.id.contains('#'))
        {
            *name_count.entry(node.name.as_str()).or_default() += 1;
        }
        let label = |file: usize| {
            let node = &self.nodes[file];
            let folder = node
                .path
                .as_deref()
                .and_then(|path| path.rsplit('/').nth(1));
            match folder {
                Some(folder) if name_count.get(node.name.as_str()).copied().unwrap_or(0) > 1 => {
                    format!("{folder}/{}", node.name)
                }
                _ => node.name.clone(),
            }
        };
        let mut key_files = BTreeMap::new();
        let mut files = 0;
        for layer in &self.parts {
            let mut members: Vec<usize> = (0..self.nodes.len())
                .filter(|&node| {
                    self.layer_of(node)
                        .is_some_and(|found| found.id == layer.id)
                })
                .collect();
            files += members.len();
            members.sort_by(|&a, &b| {
                links(b)
                    .cmp(&links(a))
                    .then_with(|| self.nodes[a].id.cmp(&self.nodes[b].id))
            });
            let names: Vec<String> = members
                .iter()
                .take(files_per_layer)
                .map(|&file| label(file))
                .collect();
            key_files.insert(format!("layer:{}", layer.id), names);
        }
        Overview {
            view,
            key_files,
            files,
        }
    }

    // -----------------------------------------------------------------------
    // Understand-Anything's knowledge-graph.json
    // -----------------------------------------------------------------------

    /// The id Understand-Anything gives a node: `file:src/a.ts`,
    /// `function:src/a.ts:add`. Folders have no node there.
    fn ua_id(&self, node: usize) -> Option<String> {
        let found = &self.nodes[node];
        let path = found.path.as_deref()?;
        let symbol = found
            .id
            .rsplit_once('#')
            .map(|(_, name)| name)
            .unwrap_or(&found.name);
        Some(match found.kind {
            // Folders have no node there, and data is not exported yet.
            NodeKind::Module | NodeKind::Data => return None,
            NodeKind::File => format!("file:{path}"),
            NodeKind::Document => format!("document:{path}"),
            NodeKind::Config => format!("config:{path}"),
            NodeKind::Function => format!("function:{path}:{symbol}"),
            NodeKind::Class => format!("class:{path}:{symbol}"),
        })
    }

    /// The graph in the shape of Understand-Anything's
    /// `knowledge-graph.json` (version 1.0.0), so its tools can read it.
    pub fn ua_json(&self, name: &str, commit: Option<&str>, tour: &Tour) -> Value {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for (index, node) in self.nodes.iter().enumerate() {
            let Some(id) = self.ua_id(index) else {
                continue;
            };
            let lines = match (node.start_line, node.end_line) {
                (Some(start), Some(end)) => Some((start, end)),
                _ => None,
            };
            let length = lines.map_or(0, |(start, end)| end.saturating_sub(start) + 1);
            let mut tags: Vec<&str> = node.subkind.as_deref().into_iter().collect();
            if node.exported {
                tags.push("exported");
            }
            let mut entry = json!({
                "id": id,
                "type": node.kind.as_str(),
                "name": node.name,
                "filePath": node.path,
                "summary": node.doc.as_ref().or(node.summary.as_ref()).cloned().unwrap_or_default(),
                "tags": tags,
                "complexity": if length > 150 { "complex" } else if length > 40 { "moderate" } else { "simple" },
            });
            if let Some((start, end)) = lines {
                entry["lineRange"] = json!([start, end]);
            }
            nodes.push(entry);
            for &child in &self.children[index] {
                if let Some(child_id) = self.ua_id(child) {
                    edges.push(json!({ "source": id, "target": child_id, "type": "contains", "direction": "forward", "weight": 1.0 }));
                }
            }
        }
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            let (Some(source), Some(target)) = (self.ua_id(src), self.ua_id(dst)) else {
                continue;
            };
            let weight = match (edge.kind, edge.confidence) {
                (_, Confidence::Inferred) => 0.5,
                (EdgeKind::Inherits | EdgeKind::Implements, _) => 0.9,
                (EdgeKind::Calls | EdgeKind::Renders, _) => 0.8,
                (EdgeKind::TestedBy, _) => 0.6,
                _ => 0.7,
            };
            edges.push(json!({
                "source": source,
                "target": target,
                "type": edge.kind.as_str(),
                "direction": "forward",
                "weight": weight,
            }));
        }

        let layers: Vec<Value> = self
            .parts
            .iter()
            .filter_map(|layer| {
                let members: Vec<String> = (0..self.nodes.len())
                    .filter(|&node| self.layer_of(node).is_some_and(|found| found.id == layer.id))
                    .filter_map(|node| self.ua_id(node))
                    .collect();
                (!members.is_empty()).then(|| {
                    json!({ "id": format!("layer:{}", layer.id), "name": layer.name, "description": layer.description, "nodeIds": members })
                })
            })
            .collect();
        let steps: Vec<Value> = tour
            .steps
            .iter()
            .enumerate()
            .map(|(number, step)| {
                let about = step
                    .node
                    .as_ref()
                    .and_then(|id| self.by_id.get(id))
                    .and_then(|&node| self.ua_id(node));
                json!({
                    "order": number + 1,
                    "title": step.title,
                    "description": step.text,
                    "nodeIds": about.into_iter().collect::<Vec<_>>(),
                })
            })
            .collect();

        // Its keys sorted on purpose, so `und export` writes the same text
        // in every build. See `json_order`.
        crate::json_order::sorted(json!({
            "version": "1.0.0",
            "kind": "codebase",
            "project": {
                "name": name,
                "languages": self.languages().into_keys().collect::<Vec<_>>(),
                "frameworks": [],
                "description": "",
                "analyzedAt": iso_utc(now_seconds()),
                "gitCommitHash": commit.unwrap_or(""),
            },
            "nodes": nodes,
            "edges": edges,
            "layers": layers,
            "tour": steps,
        }))
    }

    // -----------------------------------------------------------------------
    // Mermaid diagram for a README
    // -----------------------------------------------------------------------

    /// The layers of the project as a diagram in Mermaid's language.
    /// GitHub draws it when it is pasted into a README inside a
    /// ```mermaid block.
    pub fn mermaid(&self) -> String {
        let overview = self.top_picture(0);
        let name = |id: &str| format!("l_{}", id.trim_start_matches("layer:").replace('-', "_"));
        let mut text = String::from("flowchart TD\n");
        for node in &overview.view.nodes {
            // Inside a label, a double quote is written `#quot;`.
            let label = node.label.replace('"', "#quot;");
            text.push_str(&format!(
                "    {}[\"{label}<br/>{}\"]\n",
                name(&node.id),
                count(node.weight, "file")
            ));
        }
        for edge in &overview.view.edges {
            text.push_str(&format!(
                "    {} -->|{}| {}\n",
                name(&edge.src),
                edge.count,
                name(&edge.dst)
            ));
            // One line of the map can stand for both directions.
            if edge.back_count > 0 {
                text.push_str(&format!(
                    "    {} -->|{}| {}\n",
                    name(&edge.dst),
                    edge.back_count,
                    name(&edge.src)
                ));
            }
        }
        text
    }
}

/// One color per layer, readable on both light and dark backgrounds.
pub(crate) fn layer_color(layer_id: &str) -> &'static str {
    // A part's id starts with its kind: `server`, `server-backend`.
    let kind = layer_id.split('-').next().unwrap_or(layer_id);
    match kind {
        "web" | "phone" | "desktop" => "#4f8fe6",
        "server" => "#a274e0",
        "cli" => "#e0733f",
        "ml" => "#d4629f",
        "library" => "#3fae6f",
        "code" => "#2f9fb5",
        "extras" | "examples" | "demos" | "developer" | "speed" => "#c9952b",
        "scripts" => "#74ad3f",
        "config" => "#7d8794",
        "test" => "#2fae9a",
        "docs" => "#a3987a",
        _ => "#2f9fb5",
    }
}

/// Brighter dark-surface accent per layer for interactive dark UI (`#0A0B0E`).
pub(crate) fn dark_layer_color(layer_id: &str) -> &'static str {
    let kind = layer_id.split('-').next().unwrap_or(layer_id);
    match kind {
        "web" | "phone" | "desktop" => "#6ba6ff",
        "server" => "#b98dff",
        "cli" => "#f0925c",
        "ml" => "#e57eb5",
        "library" => "#54cc8a",
        "code" => "#52c4d9",
        "extras" | "examples" | "demos" | "developer" | "speed" => "#e0b354",
        "scripts" => "#8fd158",
        "config" => "#9aa5b5",
        "test" => "#4cc7b2",
        "docs" => "#c9bc90",
        _ => "#52c4d9",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_the_iso_way() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_utc(1_795_813_509), "2026-11-27T21:05:09Z");
    }

    #[test]
    fn text_is_made_safe_for_svg() {
        assert_eq!(escape_xml("a<b> & \"c\""), "a&lt;b&gt; &amp; &quot;c&quot;");
    }
}
