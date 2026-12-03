//! Ways to take the map out of the program and share it:
//!
//! - `bundle`   everything the web UI needs, for one offline HTML file
//! - `ua_json`  the `knowledge-graph.json` format of Understand-Anything
//! - `svg`      a picture of the project's parts, for a README
//! - `mermaid`  the same picture as a diagram GitHub draws by itself
//!
//! Nothing here contains the folder the project lives in on this
//! computer, so an export can be published without showing it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};

use crate::model::{Confidence, EdgeKind, NodeKind};
use crate::rehearse::Question;
use crate::store::Store;
use crate::tour::Tour;
use crate::view::{GraphIndex, NodeDetail, SearchHit, View, ViewNode, ROOT_VIEW};

/// How many Rehearse questions an offline file carries.
const BUNDLED_QUESTIONS: usize = 40;

/// Everything the web UI asks the server for, worked out ahead of time.
#[derive(Serialize)]
pub struct Bundle {
    pub project: Value,
    /// The first page: see `overview.rs`.
    pub overview: crate::overview::Overview,
    pub views: BTreeMap<String, View>,
    pub nodes: BTreeMap<String, NodeDetail>,
    pub search: Vec<SearchHit>,
    pub tour: Tour,
    pub questions: Vec<Question>,
    /// File path -> the parts of its walk-through.
    pub lessons: BTreeMap<String, Value>,
}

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

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Text made safe to put inside SVG or HTML.
fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// "1 file", "3 files"
fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The top view, and for each of its layers the names of its most
/// connected files (the ones worth naming in a small picture).
struct Overview {
    view: View,
    key_files: BTreeMap<String, Vec<String>>,
    files: usize,
}

impl GraphIndex {
    fn top_picture(&self, files_per_layer: usize) -> Overview {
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

    /// Every view that can be reached from the top one.
    pub(crate) fn all_views(&self) -> BTreeMap<String, View> {
        let mut views = BTreeMap::new();
        let mut todo = VecDeque::from([ROOT_VIEW.to_string()]);
        while let Some(id) = todo.pop_front() {
            if views.contains_key(&id) {
                continue;
            }
            let Some(view) = self.view(&id) else { continue };
            todo.extend(view.nodes.iter().filter_map(|node| node.opens.clone()));
            views.insert(id, view);
        }
        views
    }

    /// Everything the web UI needs to work without the `und` program.
    /// `name` is the project's name, `read` gives the text of a file.
    pub fn bundle(
        &self,
        store: &Store,
        name: &str,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Bundle> {
        let mut nodes = BTreeMap::new();
        let mut search = Vec::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if node.kind == NodeKind::Module {
                continue;
            }
            if let Some(detail) = self.node_detail(&node.id) {
                nodes.insert(node.id.clone(), detail);
            }
            search.push(SearchHit {
                id: node.id.clone(),
                name: node.name.clone(),
                kind: node.kind.as_str(),
                subkind: node.subkind.clone(),
                path: node.path.clone(),
                line: node.start_line,
                home_view: self.home_view_of(index),
            });
        }
        let mut lessons = BTreeMap::new();
        for (path, lesson) in store.lessons()? {
            if let Ok(parts) = serde_json::from_str::<Value>(&lesson) {
                lessons.insert(path, crate::json_order::sorted(parts));
            }
        }
        Ok(Bundle {
            project: crate::json_order::sorted(json!({
                "name": name,
                // Left empty on purpose: see the note at the top of this file.
                "root": "",
                "scanned_at": store.meta("scanned_at")?,
                "nodes": self.node_count(),
                "edges": self.edge_count(),
                "languages": self.languages(),
            })),
            overview: self.overview(),
            views: self.all_views(),
            nodes,
            search,
            tour: self.tour(store.meta("tour")?.as_deref()),
            questions: self.rehearse(BUNDLED_QUESTIONS, now_seconds(), read),
            lessons,
        })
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

        let layers: Vec<Value> = self.parts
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
    // Pictures for a README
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

    /// The layers of the project as a picture. It carries its own
    /// background and both a light and a dark set of colors, so it reads
    /// well on any page.
    pub fn svg(&self, name: &str) -> String {
        const FILES_SHOWN: usize = 3;
        const BOX_W: f64 = 216.0;
        // The layout measures `x` in box widths.
        const UNIT: f64 = BOX_W;
        const PAD: f64 = 36.0;
        const HEADER: f64 = 78.0;
        const TIP: f64 = 9.0;

        let overview = self.top_picture(FILES_SHOWN);
        let nodes = &overview.view.nodes;
        let most_files = nodes
            .iter()
            .map(|node| overview.key_files.get(&node.id).map_or(0, Vec::len))
            .max()
            .unwrap_or(0);
        let box_h = 60.0 + 16.0 * most_files as f64;

        let min_x = nodes.iter().map(|n| n.x).fold(f64::INFINITY, f64::min);
        let max_x = nodes.iter().map(|n| n.x).fold(f64::NEG_INFINITY, f64::max);
        let (min_x, max_x) = if nodes.is_empty() {
            (0.0, 0.0)
        } else {
            (min_x, max_x)
        };
        // The rows keep their order, but not the empty space the map
        // leaves between groups: a picture in a README should be compact.
        let mut rows: Vec<f64> = nodes.iter().map(|n| n.y).collect();
        rows.sort_by(f64::total_cmp);
        rows.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        let row_of = |y: f64| {
            rows.iter()
                .position(|row| (row - y).abs() < 0.01)
                .unwrap_or(0) as f64
        };
        // Rows are spaced for the tallest box, so arrows keep their room.
        let row = box_h + 62.0;
        let width = ((max_x - min_x) * UNIT + BOX_W + 2.0 * PAD).max(560.0);
        let height = HEADER + rows.len().saturating_sub(1) as f64 * row + box_h + PAD;
        let left = (width - ((max_x - min_x) * UNIT + BOX_W)) / 2.0;
        // The top-left corner of a node's box.
        let corner = |node: &ViewNode| {
            (
                left + (node.x - min_x) * UNIT,
                HEADER + row_of(node.y) * row,
            )
        };
        let by_id: BTreeMap<&str, &ViewNode> =
            nodes.iter().map(|node| (node.id.as_str(), node)).collect();

        let title = format!("Map of {name}");
        let subtitle = format!(
            "{} in {}. An arrow from A to B means A uses B.",
            count(overview.files, "file"),
            count(nodes.len(), "part")
        );
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\" role=\"img\" aria-labelledby=\"und-title und-desc\">\n\
             <title id=\"und-title\">{}</title>\n<desc id=\"und-desc\">{}</desc>\n",
            escape_xml(&title),
            escape_xml(&subtitle)
        );
        svg.push_str(
            "<style>\n\
             text{font-family:system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif}\n\
             .bg{fill:#f4f6f2}.card{fill:#fff;stroke:#c5cec7}.ink{fill:#1c2a2f}.soft{fill:#56666b}\n\
             .link{fill:none;stroke:#7b8a8f}.tip{fill:#7b8a8f}.num{fill:#3c4a4f;stroke:#f4f6f2;stroke-width:5;paint-order:stroke}\n\
             @media (prefers-color-scheme:dark){\n\
             .bg{fill:#171e22}.card{fill:#212a2f;stroke:#3d4c53}.ink{fill:#e7ece8}.soft{fill:#a0adae}\n\
             .link{stroke:#7f9099}.tip{fill:#7f9099}.num{fill:#d4dcd8;stroke:#171e22}\n\
             }\n</style>\n",
        );
        svg.push_str(&format!(
            "<rect class=\"bg\" width=\"{width:.0}\" height=\"{height:.0}\" rx=\"14\"/>\n"
        ));
        svg.push_str(&format!(
            "<text class=\"ink\" x=\"{PAD}\" y=\"38\" font-size=\"20\" font-weight=\"700\">{}</text>\n\
             <text class=\"soft\" x=\"{PAD}\" y=\"59\" font-size=\"13\">{}</text>\n",
            escape_xml(&title),
            escape_xml(&subtitle)
        ));

        // Arrows first, so the boxes are drawn over their ends.
        let mut labels = String::new();
        for edge in &overview.view.edges {
            let (Some(src), Some(dst)) =
                (by_id.get(edge.src.as_str()), by_id.get(edge.dst.as_str()))
            else {
                continue;
            };
            let ((sx, sy), (dx, dy)) = (corner(src), corner(dst));
            let thickness = 1.4 + (edge.count as f64).log2().clamp(0.0, 5.0) * 0.45;
            // Arrows going down leave a little right of center, arrows going
            // up a little left, so a pair in both directions does not overlap.
            let (path, tip, mid) = if (dst.y - src.y).abs() < 0.01 {
                let forward = dx > sx;
                let (x1, x2) = if forward {
                    (sx + BOX_W, dx - TIP)
                } else {
                    (sx, dx + BOX_W + TIP)
                };
                let y = sy + box_h / 2.0 + if forward { -8.0 } else { 8.0 };
                let end = if forward { x2 + TIP } else { x2 - TIP };
                (
                    format!("M{x1:.1},{y:.1} L{x2:.1},{y:.1}"),
                    format!(
                        "M{x2:.1},{:.1} L{x2:.1},{:.1} L{end:.1},{y:.1} z",
                        y - 5.0,
                        y + 5.0
                    ),
                    ((x1 + x2) / 2.0, y - 6.0),
                )
            } else {
                let down = dst.y > src.y;
                let shift = if down { 14.0 } else { -14.0 };
                let (x1, y1) = (sx + BOX_W / 2.0 + shift, if down { sy + box_h } else { sy });
                let (x2, y2) = (
                    dx + BOX_W / 2.0 + shift,
                    if down { dy - TIP } else { dy + box_h + TIP },
                );
                let bend = (y1 + y2) / 2.0;
                let end = if down { y2 + TIP } else { y2 - TIP };
                (
                    format!(
                        "M{x1:.1},{y1:.1} C{x1:.1},{bend:.1} {x2:.1},{bend:.1} {x2:.1},{y2:.1}"
                    ),
                    format!(
                        "M{:.1},{y2:.1} L{:.1},{y2:.1} L{x2:.1},{end:.1} z",
                        x2 - 5.0,
                        x2 + 5.0
                    ),
                    ((x1 + x2) / 2.0, bend + 4.0),
                )
            };
            svg.push_str(&format!(
                "<path class=\"link\" d=\"{path}\" stroke-width=\"{thickness:.1}\"/><path class=\"tip\" d=\"{tip}\"/>\n"
            ));
            // The arrow shows the stronger direction. When the two layers
            // use each other, the label gives both numbers.
            let number = if edge.back_count > 0 {
                format!("{}, and {} back", edge.count, edge.back_count)
            } else {
                edge.count.to_string()
            };
            labels.push_str(&format!(
                "<text class=\"num\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"12\" font-weight=\"600\" text-anchor=\"middle\">{number}</text>\n",
                mid.0, mid.1
            ));
        }

        for node in nodes {
            let (x, y) = corner(node);
            let layer_id = node.id.trim_start_matches("layer:");
            svg.push_str(&format!(
                "<rect class=\"card\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{BOX_W}\" height=\"{box_h}\" rx=\"10\" stroke-width=\"1.5\"/>\n\
                 <path d=\"M{:.1},{:.1} v-1 a9,9 0 0 1 9,-9 h{:.1} a9,9 0 0 1 9,9 v1 z\" fill=\"{}\"/>\n\
                 <text class=\"ink\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"15\" font-weight=\"650\">{}</text>\n\
                 <text class=\"soft\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"12.5\">{}</text>\n",
                x + 0.75,
                y + 10.0,
                BOX_W - 19.5,
                layer_color(layer_id),
                x + 16.0,
                y + 33.0,
                escape_xml(&node.label),
                x + 16.0,
                y + 50.0,
                count(node.weight, "file"),
            ));
            for (line, file) in overview
                .key_files
                .get(&node.id)
                .into_iter()
                .flatten()
                .enumerate()
            {
                // Long names are cut so they stay inside the box.
                let shown: String = if file.chars().count() > 26 {
                    file.chars().take(25).chain(['…']).collect()
                } else {
                    file.clone()
                };
                svg.push_str(&format!(
                    "<text class=\"soft\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"12\" font-family=\"ui-monospace,SFMono-Regular,Menlo,Consolas,monospace\">{}</text>\n",
                    x + 16.0,
                    y + 70.0 + 16.0 * line as f64,
                    escape_xml(&shown)
                ));
            }
        }
        svg.push_str(&labels);
        svg.push_str("</svg>\n");
        svg
    }
}

/// One color per layer, readable on the light and on the dark background.
fn layer_color(layer_id: &str) -> &'static str {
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
