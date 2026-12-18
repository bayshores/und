//! Self-contained, offline interactive HTML map export (`und-map.html`).
//!
//! Produces a single zero-dependency HTML file embedding the project's exact
//! graph (parts, files, symbols, links, and guided tour or AI story) with
//! inline CSS and vanilla JavaScript.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::explain::ProjectStory;
use crate::export::{dark_layer_color, escape_xml, iso_utc, now_seconds};
use crate::model::{EdgeKind, NodeKind};
use crate::tour::Tour;
use crate::view::GraphIndex;

#[derive(Serialize)]
struct HtmlPayload {
    project: HtmlProject,
    parts: Vec<HtmlPart>,
    #[serde(rename = "partEdges")]
    part_edges: Vec<HtmlPartEdge>,
    files: Vec<HtmlFile>,
    tour: HtmlTour,
    story: Option<HtmlStory>,
}

#[derive(Serialize)]
struct HtmlProject {
    name: String,
    #[serde(rename = "filesCount")]
    files_count: usize,
    #[serde(rename = "partsCount")]
    parts_count: usize,
    #[serde(rename = "symbolsCount")]
    symbols_count: usize,
    #[serde(rename = "edgesCount")]
    edges_count: usize,
    languages: Vec<String>,
    #[serde(rename = "generatedAt")]
    generated_at: String,
    summary: String,
}

#[derive(Serialize)]
struct HtmlPart {
    id: String,
    name: String,
    description: String,
    color: &'static str,
    #[serde(rename = "fileCount")]
    file_count: usize,
    row: usize,
    order: usize,
    starts: bool,
    #[serde(rename = "keyFiles")]
    key_files: Vec<String>,
}

#[derive(Serialize)]
struct HtmlPartEdge {
    src: String,
    dst: String,
    count: usize,
    #[serde(rename = "backCount")]
    back_count: usize,
    kinds: Vec<&'static str>,
}

#[derive(Serialize)]
struct HtmlFileLink {
    id: String,
    #[serde(rename = "edgeKind")]
    edge_kind: &'static str,
    confidence: &'static str,
}

#[derive(Serialize)]
struct HtmlSymbol {
    id: String,
    name: String,
    kind: String,
    #[serde(rename = "startLine")]
    start_line: Option<u32>,
    #[serde(rename = "endLine")]
    end_line: Option<u32>,
    signature: Option<String>,
    doc: Option<String>,
    exported: bool,
}

#[derive(Serialize)]
struct HtmlFile {
    id: String,
    name: String,
    #[serde(rename = "partId")]
    part_id: String,
    loc: Option<u32>,
    language: Option<String>,
    description: Option<String>,
    starts: bool,
    test: bool,
    uses: Vec<HtmlFileLink>,
    #[serde(rename = "usedBy")]
    used_by: Vec<HtmlFileLink>,
    symbols: Vec<HtmlSymbol>,
}

#[derive(Serialize)]
struct HtmlTour {
    source: &'static str,
    explain: String,
    steps: Vec<HtmlTourStep>,
}

#[derive(Serialize)]
struct HtmlTourStep {
    title: String,
    text: String,
    why: String,
    node: Option<String>,
    #[serde(rename = "partId")]
    part_id: Option<String>,
}

#[derive(Serialize)]
struct HtmlStory {
    #[serde(rename = "whatItIs")]
    what_it_is: String,
    chapters: Vec<HtmlStoryChapter>,
    #[serde(rename = "pitch30s")]
    pitch_30s: Vec<String>,
}

#[derive(Serialize)]
struct HtmlStoryChapter {
    title: String,
    summary: String,
    files: Vec<String>,
    #[serde(rename = "partId")]
    part_id: Option<String>,
}

/// Escape serialized JSON so it can safely live inside a `<script>` tag.
fn safe_script_json(json: &str) -> String {
    json.replace("</", "<\\/")
        .replace("<!--", "<\\!--")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Lowercase prose lightly for display outside buttons while keeping acronyms
/// and exact code tokens intact.
fn soft_prose(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let no_dot = trimmed.strip_suffix('.').unwrap_or(trimmed);
    let mut chars = no_dot.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest: String = chars.collect();
    // Keep initial capitalization if the first word is an acronym (2+ caps)
    // or a CamelCase identifier.
    let first_word = no_dot.split_whitespace().next().unwrap_or("");
    let keep_caps = first_word.chars().skip(1).any(|c| c.is_uppercase());
    if keep_caps {
        no_dot.to_string()
    } else {
        format!("{}{rest}", first.to_lowercase())
    }
}

impl GraphIndex {
    /// Build a single, zero-dependency, offline interactive HTML map file.
    pub fn html(&self, name: &str, tour: &Tour, story: Option<&ProjectStory>) -> String {
        let overview = self.top_picture(4);
        let nodes = &overview.view.nodes;

        let mut row_ys: Vec<f64> = nodes.iter().map(|n| n.y).collect();
        row_ys.sort_by(f64::total_cmp);
        row_ys.dedup_by(|a, b| (*a - *b).abs() < 0.01);

        let mut parts: Vec<HtmlPart> = Vec::new();
        let mut part_id_set: BTreeSet<String> = BTreeSet::new();
        let mut row_counters: BTreeMap<usize, Vec<(f64, usize)>> = BTreeMap::new();
        for (idx, node) in nodes.iter().enumerate() {
            let row = row_ys
                .iter()
                .position(|y| (y - node.y).abs() < 0.01)
                .unwrap_or(0);
            row_counters.entry(row).or_default().push((node.x, idx));
        }
        let mut order_of: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        for (row, mut items) in row_counters {
            items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for (pos, (_, idx)) in items.into_iter().enumerate() {
                order_of.insert(idx, (row, pos));
            }
        }

        for (idx, node) in nodes.iter().enumerate() {
            let part_id = node.id.trim_start_matches("layer:").to_string();
            part_id_set.insert(part_id.clone());
            let (row, order) = order_of.get(&idx).copied().unwrap_or((0, idx));
            let key_files = overview
                .key_files
                .get(&node.id)
                .cloned()
                .unwrap_or_default();
            parts.push(HtmlPart {
                id: part_id.clone(),
                name: node.label.clone(),
                description: soft_prose(node.description.as_deref().unwrap_or("")),
                color: dark_layer_color(&part_id),
                file_count: node.weight,
                row,
                order,
                starts: node.starts,
                key_files,
            });
        }
        parts.sort_by_key(|p| (p.row, p.order));

        let part_edges: Vec<HtmlPartEdge> = overview
            .view
            .edges
            .iter()
            .map(|edge| HtmlPartEdge {
                src: edge.src.trim_start_matches("layer:").to_string(),
                dst: edge.dst.trim_start_matches("layer:").to_string(),
                count: edge.count,
                back_count: edge.back_count,
                kinds: edge.kinds.clone(),
            })
            .collect();

        let entry_set: BTreeSet<usize> = self.program_entry_files().into_iter().collect();
        let mut files: Vec<HtmlFile> = Vec::new();
        let mut symbols_count = 0usize;

        for (index, node) in self.nodes.iter().enumerate() {
            if !matches!(
                node.kind,
                NodeKind::File | NodeKind::Document | NodeKind::Config
            ) {
                continue;
            }
            let Some(part) = self.layer_of(index) else {
                continue;
            };
            if !part_id_set.contains(&part.id) {
                continue;
            }
            let detail = self.node_detail(&node.id);
            let uses = detail
                .as_ref()
                .map(|d| {
                    d.uses
                        .iter()
                        .filter(|n| n.edge_kind != EdgeKind::TestedBy.as_str())
                        .map(|n| HtmlFileLink {
                            id: n.id.clone(),
                            edge_kind: n.edge_kind,
                            confidence: n.confidence,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let used_by = detail
                .as_ref()
                .map(|d| {
                    d.used_by
                        .iter()
                        .filter(|n| n.edge_kind != EdgeKind::TestedBy.as_str())
                        .map(|n| HtmlFileLink {
                            id: n.id.clone(),
                            edge_kind: n.edge_kind,
                            confidence: n.confidence,
                        })
                        .collect()
                })
                .unwrap_or_default();

            let symbols: Vec<HtmlSymbol> = self
                .symbols_of_file(index)
                .into_iter()
                .map(|sym_idx| {
                    let sym = &self.nodes[sym_idx];
                    HtmlSymbol {
                        id: sym.id.clone(),
                        name: sym.name.clone(),
                        kind: sym
                            .subkind
                            .clone()
                            .unwrap_or_else(|| sym.kind.as_str().to_string()),
                        start_line: sym.start_line,
                        end_line: sym.end_line,
                        signature: sym.signature.clone(),
                        doc: sym
                            .doc
                            .as_ref()
                            .or(sym.summary.as_ref())
                            .map(|t| soft_prose(t)),
                        exported: sym.exported,
                    }
                })
                .collect();
            symbols_count += symbols.len();

            files.push(HtmlFile {
                id: node.id.clone(),
                name: node.name.clone(),
                part_id: part.id.clone(),
                loc: node.loc,
                language: node.subkind.clone(),
                description: node
                    .doc
                    .as_ref()
                    .or(node.summary.as_ref())
                    .map(|t| soft_prose(t)),
                starts: entry_set.contains(&index),
                test: self.is_test(index),
                uses,
                used_by,
                symbols,
            });
        }
        files.sort_by(|a, b| a.id.cmp(&b.id));

        let part_for_node = |id: &str| -> Option<String> {
            let idx = self.node_index(id)?;
            let file_idx = self.file_of(idx)?;
            self.layer_of(file_idx).map(|p| p.id.clone())
        };

        let tour_steps: Vec<HtmlTourStep> = tour
            .steps
            .iter()
            .map(|step| {
                let part_id = step.node.as_deref().and_then(part_for_node);
                HtmlTourStep {
                    title: soft_prose(&step.title),
                    text: soft_prose(&step.text),
                    why: soft_prose(&step.why),
                    node: step.node.clone(),
                    part_id,
                }
            })
            .collect();

        let html_story = story
            .filter(|s| !s.chapters.is_empty() || !s.what_it_is.is_empty())
            .map(|s| HtmlStory {
                what_it_is: soft_prose(&s.what_it_is),
                chapters: s
                    .chapters
                    .iter()
                    .map(|ch| {
                        let part_id = ch
                            .files
                            .iter()
                            .find_map(|f| part_for_node(f));
                        HtmlStoryChapter {
                            title: soft_prose(&ch.title),
                            summary: soft_prose(&ch.summary),
                            files: ch.files.clone(),
                            part_id,
                        }
                    })
                    .collect(),
                pitch_30s: s.pitch_30s.iter().map(|line| soft_prose(line)).collect(),
            });

        let summary = html_story
            .as_ref()
            .map(|s| s.what_it_is.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let first = crate::manifest::first_sentence(&tour.explain);
                soft_prose(first)
            });

        let payload = HtmlPayload {
            project: HtmlProject {
                name: name.to_string(),
                files_count: files.len(),
                parts_count: parts.len(),
                symbols_count,
                edges_count: self.edges.len(),
                languages: self.languages().into_keys().collect(),
                generated_at: iso_utc(now_seconds()),
                summary,
            },
            parts,
            part_edges,
            files,
            tour: HtmlTour {
                source: tour.source,
                explain: soft_prose(&tour.explain),
                steps: tour_steps,
            },
            story: html_story,
        };

        let raw_json = serde_json::to_string(&payload).expect("HtmlPayload always serializes");
        let embedded = safe_script_json(&raw_json);
        let safe_name = escape_xml(name);

        HTML_TEMPLATE
            .replace("__UND_TITLE__", &safe_name)
            .replace("__UND_DATA__", &embedded)
    }
}

const HTML_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>__UND_TITLE__ — und map</title>
<style>
:root {
  --bg: #0A0B0E;
  --frame: #101218;
  --panel: #141720;
  --panel-hi: #1A1E2A;
  --rail: #0C0E14;
  --pill-active: #232838;
  --border: rgba(255, 255, 255, 0.08);
  --border-hi: rgba(255, 255, 255, 0.16);
  --ink: #ECEDF2;
  --muted: #9BA3B4;
  --dim: #6C7486;
  --accent: #6BA6FF;
  --font-ui: "B612", "Avenir Next", "Century Gothic", "Trebuchet MS", sans-serif;
  --font-mono: "B612 Mono", "JetBrains Mono", "Menlo", "Cascadia Mono", ui-monospace, monospace;
  --radius-frame: 18px;
  --radius-card: 14px;
  --radius-btn: 999px;
}
*, *::before, *::after { box-sizing: border-box; }
html, body {
  margin: 0;
  padding: 0;
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-ui);
  font-size: 14px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
  overflow-x: hidden;
}
button, input {
  font-family: inherit;
  color: inherit;
}
.shell {
  max-width: 1360px;
  margin: 0 auto;
  padding: 16px 20px 44px;
}
.topbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
  background: var(--frame);
  border: 1px solid var(--border);
  border-top-color: rgba(255, 255, 255, 0.13);
  border-radius: var(--radius-frame);
  padding: 10px 14px;
  margin-bottom: 18px;
}
.brand {
  display: flex;
  align-items: baseline;
  gap: 12px;
  min-width: 0;
  flex-wrap: wrap;
}
.logo {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  font-family: var(--font-mono);
  font-weight: 700;
  font-size: 15px;
  letter-spacing: -0.02em;
  color: var(--ink);
  flex-shrink: 0;
}
.logo-cursor {
  display: inline-block;
  width: 7px;
  height: 14px;
  background: var(--accent);
  border-radius: 1.5px;
}
.project-name {
  font-weight: 600;
  font-size: 15px;
  color: var(--accent);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 280px;
}
.project-meta {
  font-size: 13px;
  color: var(--muted);
  white-space: nowrap;
}
.pill-rail {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  background: var(--rail);
  border: 1px solid var(--border);
  border-radius: var(--radius-btn);
  padding: 3px;
  flex-shrink: 0;
}
.tab-btn {
  appearance: none;
  border: 1px solid transparent;
  background: transparent;
  color: var(--muted);
  font-size: 13px;
  font-weight: 500;
  padding: 6px 14px;
  border-radius: var(--radius-btn);
  cursor: pointer;
  transition: background 120ms ease, color 120ms ease, border-color 120ms ease;
  white-space: nowrap;
}
.tab-btn:hover {
  color: var(--ink);
  background: rgba(255, 255, 255, 0.04);
}
.tab-btn[aria-selected="true"] {
  background: var(--pill-active);
  color: var(--ink);
  border-color: var(--border-hi);
}
.search-wrap {
  display: flex;
  align-items: center;
  gap: 8px;
  background: var(--rail);
  border: 1px solid var(--border);
  border-radius: var(--radius-btn);
  padding: 5px 12px;
  min-width: 210px;
  max-width: 300px;
  flex: 1 1 210px;
}
.search-wrap:focus-within {
  border-color: var(--accent);
}
.search-input {
  width: 100%;
  border: 0;
  outline: 0;
  background: transparent;
  font-size: 13px;
  color: var(--ink);
}
.search-input::placeholder {
  color: var(--dim);
}
.btn {
  appearance: none;
  border: 1px solid var(--border-hi);
  background: linear-gradient(180deg, #202534 0%, #171B27 100%);
  color: var(--ink);
  font-size: 13px;
  font-weight: 500;
  padding: 6px 13px;
  border-radius: var(--radius-btn);
  cursor: pointer;
  transition: border-color 120ms ease, background 120ms ease, transform 80ms ease;
  white-space: nowrap;
}
.btn:hover:not(:disabled) {
  border-color: rgba(255, 255, 255, 0.28);
  background: linear-gradient(180deg, #272D40 0%, #1D2231 100%);
}
.btn:active:not(:disabled) {
  transform: translateY(1px);
}
.btn:disabled {
  opacity: 0.38;
  cursor: default;
}
.btn-primary {
  background: linear-gradient(180deg, #7AB1FF 0%, #5B96F0 100%);
  color: #090C12;
  border-color: rgba(255, 255, 255, 0.3);
  font-weight: 600;
}
.btn-primary:hover:not(:disabled) {
  background: linear-gradient(180deg, #8BBCFF 0%, #6AA2F5 100%);
}
.btn-ghost {
  background: transparent;
  border-color: transparent;
  color: var(--muted);
  padding: 4px 8px;
}
.btn-ghost:hover:not(:disabled) {
  color: var(--ink);
  background: rgba(255, 255, 255, 0.05);
}

.workspace {
  background: var(--frame);
  border: 1px solid var(--border);
  border-top-color: rgba(255, 255, 255, 0.11);
  border-radius: var(--radius-frame);
  padding: 22px;
}
.intro-line {
  margin: 0 0 18px;
  font-size: 15px;
  color: var(--muted);
  max-width: 820px;
}

/* Unified Overview Parts Map */
.map-stage {
  position: relative;
  padding: 8px 0 4px;
}
.map-wires {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
  overflow: visible;
}
.wire-path {
  fill: none;
  stroke: rgba(155, 163, 180, 0.28);
  pointer-events: stroke;
  cursor: pointer;
  transition: stroke 140ms ease, opacity 140ms ease, stroke-width 140ms ease;
}
.wire-path:hover,
.wire-path.active {
  opacity: 1;
}
.wire-path.dim {
  opacity: 0.12;
}
.wire-badge {
  pointer-events: none;
  font-family: var(--font-mono);
  font-size: 11px;
  fill: var(--muted);
}
.part-dot {
  display: inline-block;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex-shrink: 0;
  margin-right: 6px;
}
.map-rows {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 44px;
  z-index: 1;
}
.map-row {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 20px;
}
.part-card {
  position: relative;
  width: 300px;
  max-width: 100%;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-card);
  padding: 16px 16px 14px;
  cursor: pointer;
  display: flex;
  flex-direction: column;
  gap: 8px;
  text-align: left;
  transition: border-color 140ms ease, background 140ms ease, opacity 140ms ease, transform 120ms ease;
  overflow: hidden;
}
.part-card::before {
  content: "";
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  height: 3px;
  background: var(--part-color, var(--accent));
}
.part-card:hover, .part-card:focus-visible {
  background: var(--panel-hi);
  border-color: var(--part-color, var(--border-hi));
  outline: none;
  transform: translateY(-1px);
}
.part-card.dim {
  opacity: 0.42;
}
.part-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
}
.part-title {
  font-size: 16px;
  font-weight: 600;
  color: var(--part-color, var(--ink));
  word-break: break-word;
}
.part-count {
  font-size: 12.5px;
  color: var(--muted);
  white-space: nowrap;
  flex-shrink: 0;
}
.part-desc {
  margin: 0;
  font-size: 13.5px;
  color: var(--muted);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.part-links {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 10px;
  font-size: 12.5px;
  color: var(--dim);
  padding-top: 2px;
}
.inline-part-link {
  border: 0;
  background: transparent;
  padding: 0;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  text-decoration: underline;
  text-decoration-color: transparent;
  text-underline-offset: 3px;
}
.inline-part-link:hover {
  text-decoration-color: currentColor;
}

/* Part & File Inspector View */
.view-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  padding-bottom: 16px;
  border-bottom: 1px solid var(--border);
  margin-bottom: 18px;
}
.view-header-left {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
  flex-wrap: wrap;
}
.view-heading {
  margin: 0;
  font-size: 19px;
  font-weight: 600;
  word-break: break-word;
}
.view-sub {
  margin: 0;
  font-size: 13.5px;
  color: var(--muted);
}
.file-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
  gap: 12px;
}
.file-card {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-card);
  padding: 13px 14px;
  cursor: pointer;
  display: flex;
  flex-direction: column;
  gap: 6px;
  text-align: left;
  transition: border-color 120ms ease, background 120ms ease;
}
.file-card:hover, .file-card:focus-visible {
  background: var(--panel-hi);
  border-color: var(--border-hi);
  outline: none;
}
.file-card-top {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}
.code-path {
  font-family: var(--font-mono);
  font-size: 13px;
  color: var(--ink);
  word-break: break-all;
}
.file-stat {
  font-size: 12px;
  color: var(--dim);
  white-space: nowrap;
  flex-shrink: 0;
}
.file-summary {
  margin: 0;
  font-size: 13px;
  color: var(--muted);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.inspector-split {
  display: grid;
  grid-template-columns: minmax(250px, 320px) minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}
.file-list-col {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-card);
  padding: 8px;
  max-height: 68vh;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 3px;
}
.file-row {
  appearance: none;
  border: 1px solid transparent;
  background: transparent;
  border-radius: 10px;
  padding: 8px 10px;
  text-align: left;
  cursor: pointer;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
}
.file-row:hover {
  background: rgba(255, 255, 255, 0.04);
}
.file-row.selected {
  background: var(--pill-active);
  border-color: var(--border-hi);
}
.inspector-pane {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-card);
  padding: 18px 20px;
  display: flex;
  flex-direction: column;
  gap: 18px;
  min-width: 0;
}
.inspector-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.inspector-path {
  font-family: var(--font-mono);
  font-size: 16px;
  font-weight: 600;
  color: var(--ink);
  word-break: break-all;
}
.inspector-facts {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 13px;
  color: var(--muted);
}
.links-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(230px, 1fr));
  gap: 14px;
}
.section-box {
  background: var(--rail);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 12px 14px;
}
.section-title {
  margin: 0 0 8px;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--ink);
}
.link-list {
  display: flex;
  flex-direction: column;
  gap: 5px;
}
.link-jump {
  appearance: none;
  border: 1px solid transparent;
  background: transparent;
  border-radius: 8px;
  padding: 5px 8px;
  text-align: left;
  cursor: pointer;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
}
.link-jump:hover {
  background: rgba(255, 255, 255, 0.05);
  border-color: var(--border);
}
.link-kind {
  font-size: 12px;
  color: var(--dim);
  white-space: nowrap;
}
.symbol-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.symbol-row {
  background: var(--rail);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 9px 12px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.symbol-row.highlight {
  border-color: var(--accent);
  background: rgba(107, 166, 255, 0.09);
}
.symbol-top {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}
.symbol-main {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
  flex-wrap: wrap;
}
.symbol-kind {
  font-size: 12px;
  color: var(--dim);
}
.symbol-name {
  font-family: var(--font-mono);
  font-size: 13.5px;
  font-weight: 600;
  color: var(--ink);
  word-break: break-word;
}
.symbol-cite {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--accent);
  white-space: nowrap;
}
.symbol-sig {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--muted);
  overflow-x: auto;
  white-space: pre;
}

/* Story / Walkthrough View */
.story-wrap {
  max-width: 900px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  gap: 16px;
}
.story-lead {
  margin: 0;
  font-size: 15px;
  color: var(--muted);
}
.story-nav {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.step-dots {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.step-dot {
  appearance: none;
  border: 1px solid var(--border);
  background: var(--panel);
  color: var(--muted);
  font-size: 12.5px;
  font-weight: 500;
  min-width: 30px;
  height: 30px;
  padding: 0 9px;
  border-radius: var(--radius-btn);
  cursor: pointer;
}
.step-dot:hover {
  border-color: var(--border-hi);
  color: var(--ink);
}
.step-dot.active {
  background: var(--pill-active);
  color: var(--ink);
  border-color: var(--accent);
}
.story-card {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-card);
  padding: 20px 22px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.story-title {
  margin: 0;
  font-size: 20px;
  font-weight: 600;
}
.story-body {
  margin: 0;
  font-size: 15px;
  color: var(--ink);
  line-height: 1.6;
}
.story-files {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  padding-top: 4px;
}
.parts-strip {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.part-chip {
  appearance: none;
  border: 1px solid var(--border);
  background: var(--rail);
  border-radius: var(--radius-btn);
  padding: 5px 12px;
  font-size: 12.5px;
  cursor: pointer;
  color: var(--muted);
  transition: border-color 120ms ease, background 120ms ease;
}
.part-chip.lit {
  border-color: var(--part-color, var(--accent));
  color: var(--part-color, var(--ink));
  background: var(--panel-hi);
  font-weight: 600;
}

/* Search View */
.search-bar-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  margin-bottom: 14px;
}
.search-results {
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.hit-row {
  appearance: none;
  border: 1px solid var(--border);
  background: var(--panel);
  border-radius: 12px;
  padding: 11px 14px;
  text-align: left;
  cursor: pointer;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
  width: 100%;
  flex-wrap: wrap;
}
.hit-row:hover {
  background: var(--panel-hi);
  border-color: var(--border-hi);
}
.empty-note {
  margin: 18px 0;
  font-size: 14px;
  color: var(--muted);
}
.footer-note {
  margin-top: 14px;
  font-size: 12.5px;
  color: var(--dim);
  display: flex;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
}

@media (max-width: 860px) {
  .shell { padding: 12px 12px 32px; }
  .workspace { padding: 14px; }
  .inspector-split { grid-template-columns: 1fr; }
  .file-list-col { max-height: 240px; }
  .part-card { width: 100%; }
  .search-wrap { max-width: none; flex: 1 1 100%; }
}
</style>
</head>
<body>
<div class="shell">
  <header class="topbar">
    <div class="brand">
      <span class="logo">und<span class="logo-cursor" aria-hidden="true"></span></span>
      <span id="project-name" class="project-name">__UND_TITLE__</span>
      <span id="project-meta" class="project-meta"></span>
    </div>
    <nav class="pill-rail" role="tablist" aria-label="Views">
      <button id="tab-overview" class="tab-btn" role="tab" aria-selected="true" type="button">Overview</button>
      <button id="tab-story" class="tab-btn" role="tab" aria-selected="false" type="button">Story</button>
      <button id="tab-search" class="tab-btn" role="tab" aria-selected="false" type="button">Search</button>
    </nav>
    <div class="search-wrap">
      <input id="quick-search" class="search-input" type="search" placeholder="find a file, function, or part" aria-label="Find a file, function, or part">
    </div>
  </header>
  <main id="app" class="workspace"></main>
  <footer class="footer-note">
    <span>exact map, read from the code</span>
    <span id="footer-langs"></span>
  </footer>
</div>

<script id="und-data" type="application/json">__UND_DATA__</script>
<script>
(function () {
  "use strict";
  const DATA = JSON.parse(document.getElementById("und-data").textContent);

  const partById = new Map();
  for (const p of DATA.parts) partById.set(p.id, p);

  const fileById = new Map();
  const filesByPart = new Map();
  for (const f of DATA.files) {
    fileById.set(f.id, f);
    if (!filesByPart.has(f.partId)) filesByPart.set(f.partId, []);
    filesByPart.get(f.partId).push(f);
  }

  const outEdgesByPart = new Map();
  const inEdgesByPart = new Map();
  for (const e of DATA.partEdges) {
    if (!outEdgesByPart.has(e.src)) outEdgesByPart.set(e.src, []);
    outEdgesByPart.get(e.src).push({ target: e.dst, count: e.count });
    if (!inEdgesByPart.has(e.dst)) inEdgesByPart.set(e.dst, []);
    inEdgesByPart.get(e.dst).push({ target: e.src, count: e.count });
    if (e.backCount > 0) {
      if (!outEdgesByPart.has(e.dst)) outEdgesByPart.set(e.dst, []);
      outEdgesByPart.get(e.dst).push({ target: e.src, count: e.backCount });
      if (!inEdgesByPart.has(e.src)) inEdgesByPart.set(e.src, []);
      inEdgesByPart.get(e.src).push({ target: e.dst, count: e.backCount });
    }
  }

  const state = {
    tab: "overview",
    activePart: null,
    activeFile: null,
    activeSymbol: null,
    partFilter: "",
    storyIndex: 0,
    searchQuery: "",
    searchKind: "all",
    hoveredPart: null
  };

  const appEl = document.getElementById("app");
  const metaEl = document.getElementById("project-meta");
  const langsEl = document.getElementById("footer-langs");
  const quickSearch = document.getElementById("quick-search");
  const tabs = {
    overview: document.getElementById("tab-overview"),
    story: document.getElementById("tab-story"),
    search: document.getElementById("tab-search")
  };

  function esc(str) {
    return String(str == null ? "" : str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function plural(n, one) {
    return n + " " + one + (n === 1 ? "" : "s");
  }

  function partColor(partId) {
    const p = partById.get(partId);
    return p ? p.color : "#6BA6FF";
  }

  function partName(partId) {
    const p = partById.get(partId);
    return p ? p.name : partId;
  }

  function lowerPartLabel(name) {
    if (!name) return "";
    const firstWord = name.split(/\s+/)[0] || "";
    if (/[A-Z]/.test(firstWord.slice(1))) return name;
    return name.charAt(0).toLowerCase() + name.slice(1);
  }

  metaEl.textContent = plural(DATA.project.filesCount, "file") + " in " + plural(DATA.project.partsCount, "part");
  if (DATA.project.languages && DATA.project.languages.length > 0) {
    langsEl.textContent = DATA.project.languages.join(", ");
  }

  function setTab(nextTab) {
    state.tab = nextTab;
    for (const [key, btn] of Object.entries(tabs)) {
      btn.setAttribute("aria-selected", key === nextTab ? "true" : "false");
    }
    render();
  }

  function openPart(partId) {
    state.tab = "overview";
    state.activePart = partId;
    state.activeFile = null;
    state.activeSymbol = null;
    state.partFilter = "";
    for (const [key, btn] of Object.entries(tabs)) {
      btn.setAttribute("aria-selected", key === "overview" ? "true" : "false");
    }
    render();
  }

  function openFile(fileId, symbolId) {
    const file = fileById.get(fileId);
    if (!file) return;
    state.tab = "overview";
    state.activePart = file.partId;
    state.activeFile = file.id;
    state.activeSymbol = symbolId || null;
    for (const [key, btn] of Object.entries(tabs)) {
      btn.setAttribute("aria-selected", key === "overview" ? "true" : "false");
    }
    render();
    if (symbolId) {
      const target = appEl.querySelector('[data-symbol-id="' + CSS.escape(symbolId) + '"]');
      if (target) target.scrollIntoView({ block: "nearest" });
    }
  }

  tabs.overview.addEventListener("click", function () {
    state.activePart = null;
    state.activeFile = null;
    state.activeSymbol = null;
    setTab("overview");
  });
  tabs.story.addEventListener("click", function () { setTab("story"); });
  tabs.search.addEventListener("click", function () {
    setTab("search");
    quickSearch.focus();
  });

  quickSearch.addEventListener("input", function () {
    state.searchQuery = quickSearch.value;
    if (state.searchQuery.trim().length > 0 && state.tab !== "search") {
      setTab("search");
    } else if (state.tab === "search") {
      render();
    }
  });

  document.addEventListener("keydown", function (ev) {
    const tag = (ev.target && ev.target.tagName) || "";
    const inInput = tag === "INPUT" || tag === "TEXTAREA";
    if (ev.key === "/" && !inInput) {
      ev.preventDefault();
      quickSearch.focus();
      return;
    }
    if (ev.key === "Escape") {
      if (inInput) {
        ev.target.blur();
      } else if (state.tab === "overview" && state.activeFile) {
        state.activeFile = null;
        state.activeSymbol = null;
        render();
      } else if (state.tab === "overview" && state.activePart) {
        state.activePart = null;
        render();
      }
      return;
    }
    if (state.tab === "story" && !inInput) {
      const steps = storySteps();
      if (ev.key === "ArrowRight" && state.storyIndex < steps.length - 1) {
        state.storyIndex += 1;
        render();
      } else if (ev.key === "ArrowLeft" && state.storyIndex > 0) {
        state.storyIndex -= 1;
        render();
      }
    }
  });

  function storySteps() {
    if (DATA.story && DATA.story.chapters && DATA.story.chapters.length > 0) {
      return DATA.story.chapters.map(function (ch) {
        return {
          title: ch.title,
          text: ch.summary,
          files: ch.files || [],
          partId: ch.partId || null
        };
      });
    }
    return (DATA.tour.steps || []).map(function (st) {
      const files = [];
      if (st.node) {
        const fileId = st.node.split("#")[0];
        if (fileById.has(fileId)) files.push(fileId);
      }
      return {
        title: st.title,
        text: st.text,
        files: files,
        partId: st.partId || null
      };
    });
  }

  function renderOverview() {
    if (state.activePart) {
      renderPartExplorer();
      return;
    }
    const rowMap = new Map();
    for (const part of DATA.parts) {
      if (!rowMap.has(part.row)) rowMap.set(part.row, []);
      rowMap.get(part.row).push(part);
    }
    const rows = Array.from(rowMap.keys()).sort(function (a, b) { return a - b; });

    let html = "";
    if (DATA.project.summary) {
      html += '<p class="intro-line">' + esc(DATA.project.summary) + "</p>";
    } else {
      html += '<p class="intro-line">what it\'s made of — pick any part to look inside its files</p>';
    }

    html += '<div id="map-stage" class="map-stage">';
    html += '<svg id="map-wires" class="map-wires" aria-hidden="true"></svg>';
    html += '<div class="map-rows">';
    for (const r of rows) {
      html += '<div class="map-row">';
      for (const part of rowMap.get(r)) {
        const outs = (outEdgesByPart.get(part.id) || []).slice().sort(function (a, b) { return b.count - a.count; });
        const ins = (inEdgesByPart.get(part.id) || []).slice().sort(function (a, b) { return b.count - a.count; });
        let linksHtml = "";
        if (outs.length > 0) {
          linksHtml += "<span>uses " + outs.slice(0, 3).map(function (o) {
            return '<button type="button" class="inline-part-link" data-jump-part="' + esc(o.target) + '" style="color:' + esc(partColor(o.target)) + '">' + esc(lowerPartLabel(partName(o.target))) + " (" + o.count + ")</button>";
          }).join(", ") + "</span>";
        } else if (ins.length > 0) {
          linksHtml += "<span>used by " + ins.slice(0, 3).map(function (i) {
            return '<button type="button" class="inline-part-link" data-jump-part="' + esc(i.target) + '" style="color:' + esc(partColor(i.target)) + '">' + esc(lowerPartLabel(partName(i.target))) + " (" + i.count + ")</button>";
          }).join(", ") + "</span>";
        }

        html += '<div class="part-card" tabindex="0" role="button" data-part-id="' + esc(part.id) + '" style="--part-color:' + esc(part.color) + '">';
        html += '<div class="part-head">';
        html += '<span class="part-title">' + esc(lowerPartLabel(part.name)) + "</span>";
        html += '<span class="part-count">' + esc(plural(part.fileCount, "file")) + "</span>";
        html += "</div>";
        if (part.description) {
          html += '<p class="part-desc">' + esc(part.description) + "</p>";
        }
        if (linksHtml) {
          html += '<div class="part-links">' + linksHtml + "</div>";
        }
        html += "</div>";
      }
      html += "</div>";
    }
    html += "</div></div>";

    appEl.innerHTML = html;

    const cards = appEl.querySelectorAll(".part-card");
    cards.forEach(function (card) {
      const pid = card.getAttribute("data-part-id");
      card.addEventListener("click", function (ev) {
        const jump = ev.target.closest("[data-jump-part]");
        if (jump) {
          ev.stopPropagation();
          openPart(jump.getAttribute("data-jump-part"));
          return;
        }
        openPart(pid);
      });
      card.addEventListener("keydown", function (ev) {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          openPart(pid);
        }
      });
      card.addEventListener("mouseenter", function () { highlightPart(pid); });
      card.addEventListener("mouseleave", function () { highlightPart(null); });
    });

    requestAnimationFrame(drawPartWires);
  }

  function drawPartWires() {
    const stage = document.getElementById("map-stage");
    const svg = document.getElementById("map-wires");
    if (!stage || !svg) return;
    const stageRect = stage.getBoundingClientRect();
    const rects = new Map();
    stage.querySelectorAll(".part-card").forEach(function (el) {
      const r = el.getBoundingClientRect();
      rects.set(el.getAttribute("data-part-id"), {
        x: r.left - stageRect.left,
        y: r.top - stageRect.top,
        w: r.width,
        h: r.height
      });
    });

    let paths = "";
    for (const edge of DATA.partEdges) {
      const a = rects.get(edge.src);
      const b = rects.get(edge.dst);
      if (!a || !b) continue;
      const strokeW = Math.min(3.5, 1.3 + Math.log2(edge.count + 1) * 0.45).toFixed(1);
      let d;
      if (Math.abs(a.y - b.y) < 12) {
        const forward = b.x > a.x;
        const x1 = forward ? a.x + a.w : a.x;
        const x2 = forward ? b.x : b.x + b.w;
        const y = a.y + a.h * 0.5;
        d = "M" + x1.toFixed(1) + "," + y.toFixed(1) + " L" + x2.toFixed(1) + "," + y.toFixed(1);
      } else {
        const down = b.y > a.y;
        const x1 = a.x + a.w * 0.5;
        const y1 = down ? a.y + a.h : a.y;
        const x2 = b.x + b.w * 0.5;
        const y2 = down ? b.y : b.y + b.h;
        const midY = (y1 + y2) * 0.5;
        d = "M" + x1.toFixed(1) + "," + y1.toFixed(1) +
            " C" + x1.toFixed(1) + "," + midY.toFixed(1) +
            " " + x2.toFixed(1) + "," + midY.toFixed(1) +
            " " + x2.toFixed(1) + "," + y2.toFixed(1);
      }
      paths += '<path class="wire-path" data-src="' + esc(edge.src) + '" data-dst="' + esc(edge.dst) + '" d="' + d + '" stroke-width="' + strokeW + '"><title>' + esc(lowerPartLabel(partName(edge.src)) + " uses " + lowerPartLabel(partName(edge.dst)) + " (" + edge.count + ")") + "</title></path>";
    }
    svg.setAttribute("viewBox", "0 0 " + Math.max(1, Math.round(stageRect.width)) + " " + Math.max(1, Math.round(stageRect.height)));
    svg.innerHTML = paths;
    svg.querySelectorAll(".wire-path").forEach(function (wire) {
      wire.addEventListener("click", function () {
        openPart(wire.getAttribute("data-dst"));
      });
      wire.addEventListener("mouseenter", function () {
        highlightPart(wire.getAttribute("data-src"));
      });
      wire.addEventListener("mouseleave", function () {
        highlightPart(null);
      });
    });
  }

  function highlightPart(partId) {
    state.hoveredPart = partId;
    const stage = document.getElementById("map-stage");
    if (!stage) return;
    const connected = new Set();
    if (partId) {
      connected.add(partId);
      for (const e of DATA.partEdges) {
        if (e.src === partId) connected.add(e.dst);
        if (e.dst === partId) connected.add(e.src);
      }
    }
    stage.querySelectorAll(".part-card").forEach(function (card) {
      const id = card.getAttribute("data-part-id");
      card.classList.toggle("dim", Boolean(partId && !connected.has(id)));
    });
    stage.querySelectorAll(".wire-path").forEach(function (wire) {
      const src = wire.getAttribute("data-src");
      const dst = wire.getAttribute("data-dst");
      if (!partId) {
        wire.classList.remove("active", "dim");
        wire.style.stroke = "";
      } else if (src === partId || dst === partId) {
        wire.classList.add("active");
        wire.classList.remove("dim");
        wire.style.stroke = partColor(partId);
      } else {
        wire.classList.remove("active");
        wire.classList.add("dim");
        wire.style.stroke = "";
      }
    });
  }

  window.addEventListener("resize", function () {
    if (state.tab === "overview" && !state.activePart) {
      drawPartWires();
    }
  });

  function renderPartExplorer() {
    const part = partById.get(state.activePart);
    if (!part) {
      state.activePart = null;
      renderOverview();
      return;
    }
    const allFiles = filesByPart.get(part.id) || [];
    const q = state.partFilter.trim().toLowerCase();
    const visible = q
      ? allFiles.filter(function (f) {
          return f.id.toLowerCase().includes(q) || (f.description || "").toLowerCase().includes(q);
        })
      : allFiles;

    let html = '<div class="view-header">';
    html += '<div class="view-header-left">';
    html += '<button id="btn-back-parts" class="btn" type="button">Back</button>';
    html += '<div><h1 class="view-heading" style="color:' + esc(part.color) + '">' + esc(lowerPartLabel(part.name)) + "</h1>";
    if (part.description) {
      html += '<p class="view-sub">' + esc(part.description) + "</p>";
    }
    html += "</div></div>";
    html += '<div class="search-wrap" style="max-width:260px">';
    html += '<input id="part-filter" class="search-input" type="search" value="' + esc(state.partFilter) + '" placeholder="filter files in this part">';
    html += "</div></div>";

    if (state.activeFile && fileById.has(state.activeFile)) {
      const file = fileById.get(state.activeFile);
      const nameCounts = new Map();
      for (const f of visible) {
        nameCounts.set(f.name, (nameCounts.get(f.name) || 0) + 1);
      }
      html += '<div class="inspector-split">';
      html += '<div class="file-list-col">';
      for (const f of visible) {
        const sel = f.id === file.id ? " selected" : "";
        const segs = f.id.split("/");
        const displayName = (nameCounts.get(f.name) || 0) > 1 && segs.length >= 2
          ? segs[segs.length - 2] + "/" + f.name
          : f.name;
        html += '<button type="button" class="file-row' + sel + '" data-open-file="' + esc(f.id) + '">';
        html += '<span class="code-path">' + esc(displayName) + "</span>";
        html += '<span class="file-stat">' + esc(f.loc ? f.loc + " lines" : "") + "</span>";
        html += "</button>";
      }
      html += "</div>";
      html += renderFileInspectorHtml(file);
      html += "</div>";
    } else if (visible.length === 0) {
      html += '<p class="empty-note">no files match that filter</p>';
    } else {
      html += '<div class="file-grid">';
      for (const f of visible) {
        const linksCount = f.uses.length + f.usedBy.length;
        html += '<button type="button" class="file-card" data-open-file="' + esc(f.id) + '">';
        html += '<div class="file-card-top">';
        html += '<span class="code-path">' + esc(f.id) + "</span>";
        html += '<span class="file-stat">' + esc(plural(linksCount, "link")) + "</span>";
        html += "</div>";
        if (f.description) {
          html += '<p class="file-summary">' + esc(f.description) + "</p>";
        }
        html += "</button>";
      }
      html += "</div>";
    }

    appEl.innerHTML = html;

    document.getElementById("btn-back-parts").addEventListener("click", function () {
      if (state.activeFile) {
        state.activeFile = null;
        state.activeSymbol = null;
      } else {
        state.activePart = null;
      }
      render();
    });

    const filterInput = document.getElementById("part-filter");
    if (filterInput) {
      filterInput.addEventListener("input", function () {
        state.partFilter = filterInput.value;
        renderPartExplorer();
        const ref = document.getElementById("part-filter");
        if (ref) {
          ref.focus();
          ref.setSelectionRange(ref.value.length, ref.value.length);
        }
      });
    }

    appEl.querySelectorAll("[data-open-file]").forEach(function (el) {
      el.addEventListener("click", function () {
        openFile(el.getAttribute("data-open-file"));
      });
    });
  }

  function renderFileInspectorHtml(file) {
    const color = partColor(file.partId);
    const facts = [];
    if (file.language) facts.push(file.language);
    if (file.loc) facts.push(plural(file.loc, "line"));
    facts.push(plural(file.symbols.length, "symbol"));

    let html = '<section class="inspector-pane">';
    html += '<div class="inspector-head">';
    html += '<div class="inspector-path">' + esc(file.id) + "</div>";
    html += '<div class="inspector-facts">';
    html += '<span style="color:' + esc(color) + ';font-weight:600">' + esc(lowerPartLabel(partName(file.partId))) + "</span>";
    html += "<span>" + esc(facts.join(" · ")) + "</span>";
    html += "</div></div>";

    if (file.description) {
      html += '<p class="view-sub">' + esc(file.description) + "</p>";
    }

    if (file.usedBy.length > 0 || file.uses.length > 0) {
      html += '<div class="links-grid">';
      if (file.usedBy.length > 0) {
        html += '<div class="section-box"><h2 class="section-title">these use it (' + file.usedBy.length + ')</h2><div class="link-list">';
        for (const link of file.usedBy) {
          const target = fileById.get(link.id);
          const dot = target && target.partId !== file.partId
            ? '<span class="part-dot" style="background:' + esc(partColor(target.partId)) + '"></span>'
            : "";
          html += '<button type="button" class="link-jump"' + (target ? ' data-open-file="' + esc(link.id) + '"' : " disabled") + ">";
          html += '<span class="code-path">' + dot + esc(link.id) + "</span>";
          html += '<span class="link-kind">' + esc(link.edgeKind) + "</span>";
          html += "</button>";
        }
        html += "</div></div>";
      }
      if (file.uses.length > 0) {
        html += '<div class="section-box"><h2 class="section-title">it uses these (' + file.uses.length + ')</h2><div class="link-list">';
        for (const link of file.uses) {
          const target = fileById.get(link.id);
          const dot = target && target.partId !== file.partId
            ? '<span class="part-dot" style="background:' + esc(partColor(target.partId)) + '"></span>'
            : "";
          html += '<button type="button" class="link-jump"' + (target ? ' data-open-file="' + esc(link.id) + '"' : " disabled") + ">";
          html += '<span class="code-path">' + dot + esc(link.id) + "</span>";
          html += '<span class="link-kind">' + esc(link.edgeKind) + "</span>";
          html += "</button>";
        }
        html += "</div></div>";
      }
      html += "</div>";
    } else {
      html += '<p class="view-sub">no direct file links on this map</p>';
    }

    if (file.symbols.length > 0) {
      html += '<div><h2 class="section-title">inside this file</h2><div class="symbol-list">';
      for (const sym of file.symbols) {
        const cite = sym.startLine
          ? file.id + ":" + sym.startLine + (sym.endLine && sym.endLine !== sym.startLine ? "-" + sym.endLine : "")
          : file.id;
        const hi = state.activeSymbol === sym.id ? " highlight" : "";
        html += '<div class="symbol-row' + hi + '" data-symbol-id="' + esc(sym.id) + '">';
        html += '<div class="symbol-top"><div class="symbol-main">';
        html += '<span class="symbol-kind">' + esc(sym.kind) + "</span>";
        html += '<span class="symbol-name">' + esc(sym.name) + "</span>";
        html += '</div><span class="symbol-cite">' + esc(cite) + "</span></div>";
        if (sym.doc) {
          html += '<p class="view-sub">' + esc(sym.doc) + "</p>";
        } else if (sym.signature) {
          html += '<div class="symbol-sig">' + esc(sym.signature) + "</div>";
        }
        html += "</div>";
      }
      html += "</div></div>";
    }

    html += "</section>";
    return html;
  }

  function renderStory() {
    const steps = storySteps();
    if (steps.length === 0) {
      appEl.innerHTML = '<p class="empty-note">no walkthrough steps are available for this map yet</p>';
      return;
    }
    if (state.storyIndex >= steps.length) state.storyIndex = steps.length - 1;
    const step = steps[state.storyIndex];
    const leadRaw = (DATA.story && DATA.story.whatItIs) || DATA.tour.explain || "";
    const leadNorm = leadRaw.trim().toLowerCase();
    const stepNorm = (step.text || "").trim().toLowerCase();
    const showLead = Boolean(leadRaw && !stepNorm.includes(leadNorm) && !leadNorm.includes(stepNorm));
    const activePartColor = step.partId ? partColor(step.partId) : "var(--ink)";

    let html = '<div class="story-wrap">';
    if (showLead) {
      html += '<p class="story-lead">' + esc(leadRaw) + "</p>";
    }

    html += '<div class="story-nav">';
    html += '<div class="step-dots">';
    steps.forEach(function (_, idx) {
      html += '<button type="button" class="step-dot' + (idx === state.storyIndex ? " active" : "") + '" data-step-idx="' + idx + '">' + (idx + 1) + "</button>";
    });
    html += "</div>";
    html += '<div style="display:flex;gap:8px;align-items:center">';
    html += '<button id="story-prev" type="button" class="btn"' + (state.storyIndex === 0 ? " disabled" : "") + ">Previous</button>";
    html += '<button id="story-next" type="button" class="btn btn-primary"' + (state.storyIndex === steps.length - 1 ? " disabled" : "") + ">Next</button>";
    html += "</div></div>";

    html += '<article class="story-card">';
    html += '<h1 class="story-title" style="color:' + esc(activePartColor) + '">' + esc(step.title) + "</h1>";
    html += '<p class="story-body">' + esc(step.text) + "</p>";
    if (step.files.length > 0) {
      html += '<div class="story-files">';
      for (const fileId of step.files) {
        html += '<button type="button" class="btn" data-open-file="' + esc(fileId) + '">' + esc(fileId) + "</button>";
      }
      html += "</div>";
    }
    html += "</article>";

    html += '<div class="parts-strip">';
    for (const part of DATA.parts) {
      const lit = step.partId === part.id ? " lit" : "";
      html += '<button type="button" class="part-chip' + lit + '" data-open-part="' + esc(part.id) + '" style="--part-color:' + esc(part.color) + '">' + esc(lowerPartLabel(part.name)) + "</button>";
    }
    html += "</div>";

    html += "</div>";
    appEl.innerHTML = html;

    document.getElementById("story-prev").addEventListener("click", function () {
      if (state.storyIndex > 0) {
        state.storyIndex -= 1;
        renderStory();
      }
    });
    document.getElementById("story-next").addEventListener("click", function () {
      if (state.storyIndex < steps.length - 1) {
        state.storyIndex += 1;
        renderStory();
      }
    });
    appEl.querySelectorAll("[data-step-idx]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        state.storyIndex = Number(btn.getAttribute("data-step-idx"));
        renderStory();
      });
    });
    appEl.querySelectorAll("[data-open-file]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        openFile(btn.getAttribute("data-open-file"));
      });
    });
    appEl.querySelectorAll("[data-open-part]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        openPart(btn.getAttribute("data-open-part"));
      });
    });
  }

  function renderSearch() {
    const raw = state.searchQuery.trim();
    const rawLower = raw.toLowerCase();
    const terms = rawLower.split(/\s+/).filter(Boolean);

    function matches(haystack) {
      const lower = haystack.toLowerCase();
      return terms.every(function (t) { return lower.includes(t); });
    }

    function nameRank(name) {
      const lower = name.toLowerCase();
      if (lower === rawLower) return 0;
      if (lower.startsWith(rawLower)) return 1;
      if (lower.includes(rawLower)) return 2;
      return 3;
    }

    const hits = [];
    if (terms.length > 0) {
      if (state.searchKind === "all" || state.searchKind === "parts") {
        for (const p of DATA.parts) {
          if (matches(p.name + " " + p.description)) {
            hits.push({ rank: nameRank(p.name), kind: "part", title: lowerPartLabel(p.name), cite: plural(p.fileCount, "file"), partId: p.id, targetPart: p.id });
          }
        }
      }
      if (state.searchKind === "all" || state.searchKind === "files") {
        for (const f of DATA.files) {
          if (matches(f.id + " " + (f.description || ""))) {
            const r = Math.min(nameRank(f.name), nameRank(f.id) + 1);
            hits.push({ rank: r, kind: "file", title: f.id, cite: f.loc ? plural(f.loc, "line") : "", partId: f.partId, targetFile: f.id });
          }
        }
      }
      if (state.searchKind === "all" || state.searchKind === "symbols") {
        for (const f of DATA.files) {
          for (const s of f.symbols) {
            if (matches(s.name + " " + (s.signature || "") + " " + f.id)) {
              const r = nameRank(s.name) < 3 ? nameRank(s.name) : 4;
              const cite = s.startLine ? f.id + ":" + s.startLine : f.id;
              hits.push({ rank: r, kind: s.kind, title: s.name, cite: cite, partId: f.partId, targetFile: f.id, targetSymbol: s.id });
            }
          }
        }
      }
    }
    hits.sort(function (a, b) {
      return a.rank - b.rank || a.title.length - b.title.length || a.title.localeCompare(b.title);
    });

    const shown = hits.slice(0, 80);
    let html = '<div class="search-bar-row">';
    html += '<div class="pill-rail" role="group" aria-label="Filter results">';
    for (const opt of [["all", "All"], ["files", "Files"], ["symbols", "Symbols"], ["parts", "Parts"]]) {
      html += '<button type="button" class="tab-btn" data-filter-kind="' + opt[0] + '" aria-selected="' + (state.searchKind === opt[0] ? "true" : "false") + '">' + opt[1] + "</button>";
    }
    html += "</div>";
    if (terms.length > 0) {
      html += '<div style="display:flex;align-items:center;gap:10px">';
      html += '<span class="view-sub">' + esc(plural(hits.length, "match")) + "</span>";
      html += '<button id="btn-clear-search" type="button" class="btn btn-ghost">Clear</button>';
      html += "</div>";
    }
    html += "</div>";

    if (terms.length === 0) {
      html += '<p class="empty-note">type any word in the search box to filter parts, files, and symbols right away</p>';
    } else if (shown.length === 0) {
      html += '<p class="empty-note">nothing in this map matches "' + esc(raw) + '"</p>';
    } else {
      html += '<div class="search-results">';
      for (const h of shown) {
        const attrs = h.targetPart
          ? ' data-open-part="' + esc(h.targetPart) + '"'
          : ' data-open-file="' + esc(h.targetFile) + '"' + (h.targetSymbol ? ' data-open-sym="' + esc(h.targetSymbol) + '"' : "");
        html += '<button type="button" class="hit-row"' + attrs + ">";
        html += '<span class="symbol-main"><span class="symbol-kind">' + esc(h.kind) + '</span><span class="symbol-name">' + esc(h.title) + "</span></span>";
        html += '<span class="symbol-main"><span style="color:' + esc(partColor(h.partId)) + ';font-size:12.5px">' + esc(lowerPartLabel(partName(h.partId))) + '</span><span class="symbol-cite">' + esc(h.cite) + "</span></span>";
        html += "</button>";
      }
      html += "</div>";
    }

    appEl.innerHTML = html;

    const clearBtn = document.getElementById("btn-clear-search");
    if (clearBtn) {
      clearBtn.addEventListener("click", function () {
        state.searchQuery = "";
        quickSearch.value = "";
        renderSearch();
        quickSearch.focus();
      });
    }
    appEl.querySelectorAll("[data-filter-kind]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        state.searchKind = btn.getAttribute("data-filter-kind");
        renderSearch();
      });
    });
    appEl.querySelectorAll("[data-open-part]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        openPart(btn.getAttribute("data-open-part"));
      });
    });
    appEl.querySelectorAll("[data-open-file]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        openFile(btn.getAttribute("data-open-file"), btn.getAttribute("data-open-sym"));
      });
    });
  }

  function render() {
    if (state.tab === "overview") renderOverview();
    else if (state.tab === "story") renderStory();
    else renderSearch();
  }

  render();
})();
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::explain::{ProjectStory, StoryChapter};
    use crate::extract::{count_lines, extract};
    use crate::lang::{classify, FileClass};
    use crate::resolve::{build_graph, ProjectFile};
    use crate::view::GraphIndex;

    fn sample_index() -> GraphIndex {
        let mut files: Vec<ProjectFile> = [
            (
                "src/auth/login.ts",
                "/** Signs a user in and returns a session token. */\nexport function loginUser(name: string): string { return name; }\n",
            ),
            (
                "src/app/main.ts",
                "import { loginUser } from \"../auth/login\";\nexport function startApp(): string { return loginUser(\"ada\"); }\n",
            ),
        ]
        .into_iter()
        .map(|(path, source)| {
            let class = classify(path).unwrap();
            let facts = match class {
                FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                _ => None,
            };
            ProjectFile {
                path: path.to_string(),
                class,
                facts,
                loc: Some(count_lines(source)),
            }
        })
        .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        GraphIndex::new(build_graph(Path::new("/does/not/exist"), &files).graph)
    }

    #[test]
    fn html_export_is_self_contained_offline_and_escapes_script_tags() {
        let index = sample_index();
        let tour = index.generated_tour();
        let story = ProjectStory {
            what_it_is: "a sample project </script><script>alert(1)</script>".to_string(),
            chapters: vec![StoryChapter {
                title: "starting up".to_string(),
                summary: "the entry file calls loginUser".to_string(),
                features: Vec::new(),
                files: vec!["src/app/main.ts".to_string()],
                visual_hint: None,
            }],
            pitch_30s: vec!["a tiny demo app".to_string()],
        };
        let html = index.html("demo-app", &tour, Some(&story));
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<script id=\"und-data\" type=\"application/json\">"));
        assert!(html.contains("src/auth/login.ts"));
        assert!(html.contains("loginUser"));
        // Zero external CDN / network references.
        assert!(!html.contains("http://"), "must not reference http://");
        assert!(!html.contains("https://"), "must not reference https://");
        // No raw `</script>` inside embedded JSON data.
        let marker = "<script id=\"und-data\" type=\"application/json\">";
        let data_start = html.find(marker).unwrap() + marker.len();
        let data_end = html[data_start..].find("</script>").unwrap() + data_start;
        let json_slice = &html[data_start..data_end];
        assert!(
            !json_slice.contains("</script>"),
            "embedded JSON must escape </script>"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(json_slice).expect("valid embedded JSON");
        assert_eq!(parsed["project"]["name"], "demo-app");
        assert_eq!(parsed["files"].as_array().unwrap().len(), 2);
        assert_eq!(
            parsed["story"]["chapters"].as_array().unwrap()[0]["files"][0],
            "src/app/main.ts"
        );
    }
}
