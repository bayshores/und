//! Extracts code structure, logical pipeline sections, dataset references,
//! and embedded visual outputs (plots and DataFrame tables) from Jupyter
//! Notebook (`.ipynb`, nbformat 4) JSON files.
//!
//! Code cells are stitched into one virtual Python source buffer (commenting
//! out IPython `%magic` and `!shell` lines) and parsed through the existing
//! Python tree-sitter extractor so imports, dataset I/O, `sys.path` edits,
//! and calls into helper `.py` modules link into the project graph just like
//! regular Python files.

mod markdown;
mod outputs;
mod tables;

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::lang::Grammar;
pub use crate::model::PipelineStage;
use crate::model::{Def, DefKind, FileFacts};
use crate::screens::{ArtifactKind, NotebookVisualInput, NotebookVisualPayload};

pub use markdown::classify_stage;
pub use tables::{parse_html_table, parse_plain_table};

/// One extracted visual output (plot image or DataFrame table) bound to a
/// notebook section before it is associated with a specific file path.
#[derive(Debug, Clone)]
pub struct ExtractedNotebookArtifact {
    /// Section definition name inside the notebook (empty if none).
    pub section_name: String,
    /// Index of the owning `NotebookSection` inside `NotebookExtraction::facts.defs`.
    pub section_def_index: Option<usize>,
    pub cell_index: usize,
    pub output_index: usize,
    pub kind: ArtifactKind,
    pub caption: Option<String>,
    pub payload: NotebookVisualPayload,
}

/// Complete extraction result for one `.ipynb` file.
#[derive(Debug, Clone)]
pub struct NotebookExtraction {
    pub facts: FileFacts,
    /// Stitched virtual Python source whose line numbers match `facts.defs`.
    pub stitched_python: String,
    pub artifacts: Vec<ExtractedNotebookArtifact>,
}

impl NotebookExtraction {
    /// Consumes `self` and returns `(facts, stitched_python, visuals)` without
    /// cloning embedded image payloads, resolving each visual's target node id
    /// via the linker's exact `def_ids` disambiguation rules.
    pub fn into_visual_inputs(
        self,
        notebook_path: &str,
    ) -> (FileFacts, String, Vec<NotebookVisualInput>) {
        let def_ids = crate::resolve::def_ids(notebook_path, &self.facts);
        let visuals = self
            .artifacts
            .into_iter()
            .map(|item| {
                let target_node = item
                    .section_def_index
                    .and_then(|idx| def_ids.get(idx))
                    .cloned()
                    .unwrap_or_else(|| {
                        if item.section_name.is_empty() {
                            notebook_path.to_string()
                        } else {
                            format!("{notebook_path}#{}", item.section_name)
                        }
                    });
                NotebookVisualInput {
                    target_node,
                    kind: item.kind,
                    caption: item.caption,
                    cell_ref: format!("cell:{}:{}", item.cell_index, item.output_index),
                    payload: item.payload,
                }
            })
            .collect();
        (self.facts, self.stitched_python, visuals)
    }
}

/// Reads the source text of a notebook cell (or the first code cell when
/// `cell_idx` is `None`), along with a synthetic filename reflecting the cell's
/// language (for example `"cell.py"` or `"cell.md"`) for syntax highlighting.
pub fn cell_source(notebook_json: &str, cell_idx: Option<usize>) -> Option<(String, &'static str)> {
    let root: Value = serde_json::from_str(notebook_json).ok()?;
    let cells = root.get("cells")?.as_array()?;
    let cell = match cell_idx {
        Some(idx) => cells.get(idx)?,
        None => cells
            .iter()
            .find(|c| c.get("cell_type").and_then(Value::as_str) == Some("code"))?,
    };
    let source = cell.get("source")?;
    let text = match source {
        Value::String(s) => s.clone(),
        Value::Array(_) => json_text(Some(source)),
        _ => return None,
    };
    let cell_type = cell
        .get("cell_type")
        .and_then(Value::as_str)
        .unwrap_or("code");
    let filename = if cell_type == "markdown" {
        "cell.md"
    } else {
        let lang = root
            .get("metadata")
            .and_then(|m| m.get("language_info"))
            .and_then(|l| l.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("python");
        match lang.to_ascii_lowercase().as_str() {
            "rust" => "cell.rs",
            "typescript" => "cell.ts",
            "javascript" => "cell.js",
            "go" | "golang" => "cell.go",
            _ => "cell.py",
        }
    };
    Some((text, filename))
}

/// Rebuilds only the stitched virtual Python buffer for a notebook (without
/// tree-sitter parsing or base64 output decoding) so `body_hashes` can be
/// recomputed on cache hits in the exact virtual line coordinates.
pub(crate) fn stitch_python_source(source: &str) -> Option<String> {
    let root: Value = serde_json::from_str(source).ok()?;
    let cells = root.get("cells")?.as_array()?;
    let mut stitched = String::new();
    for cell in cells {
        if cell.get("cell_type").and_then(Value::as_str) != Some("code") {
            continue;
        }
        let text = json_text(cell.get("source"));
        let cell_lines: Vec<&str> = text.lines().collect();
        if !cell_lines.iter().any(|l| !l.trim().is_empty()) {
            continue;
        }
        for line in cell_lines {
            stitched.push_str(&sanitize_python_cell_line(line));
            stitched.push('\n');
        }
        stitched.push('\n');
    }
    Some(stitched)
}

pub(super) struct SectionDraft {
    pub(super) name: String,
    pub(super) heading: String,
    doc: Option<String>,
    start_line: u32,
    end_line: u32,
    code_sample: String,
}

/// Parses an nbformat 4 Jupyter Notebook JSON string and extracts:
/// - Python imports, functions, classes, and calls (via `extract(Grammar::Python, ...)`),
/// - logical `NotebookSection` definitions split by Markdown headings,
/// - dataset read/write references (`read_csv`, `to_csv`, `read_parquet`, ...),
/// - embedded plot images (`image/png`, `image/jpeg`, `image/webp`) and
///   tabular DataFrame outputs (`text/html`, `text/plain`).
pub fn extract_notebook(source: &str) -> Result<NotebookExtraction> {
    let root: Value =
        serde_json::from_str(source).map_err(|err| anyhow!("invalid notebook JSON: {err}"))?;
    let cells = root
        .get("cells")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("notebook JSON has no `cells` array"))?;

    let mut notebook_title: Option<String> = None;
    let mut notebook_summary: Option<String> = None;

    let mut current_heading: Option<String> = None;
    let mut current_md_doc: Option<String> = None;

    let mut stitched = String::new();
    let mut next_vline: u32 = 1;

    let mut sections: Vec<SectionDraft> = Vec::new();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut active_section: Option<usize> = None;
    let mut heading_changed_since_code = true;

    let mut artifacts: Vec<ExtractedNotebookArtifact> = Vec::new();

    for (cell_index, cell) in cells.iter().enumerate() {
        let cell_type = cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let text = json_text(cell.get("source"));

        if cell_type == "markdown" {
            let (first_h1, last_heading, first_para) = markdown::parse_markdown_cell(&text);
            if notebook_title.is_none() {
                notebook_title = first_h1.or_else(|| last_heading.clone());
            }
            if notebook_summary.is_none() {
                notebook_summary = first_para.clone();
            }
            if let Some(heading) = last_heading {
                current_heading = Some(heading);
                current_md_doc = first_para;
                heading_changed_since_code = true;
            } else if current_md_doc.is_none() {
                current_md_doc = first_para;
            }
            continue;
        }

        if cell_type != "code" {
            continue;
        }

        let cell_lines: Vec<&str> = text.lines().collect();
        if !cell_lines.iter().any(|l| !l.trim().is_empty()) {
            continue;
        }

        // Open or continue the active NotebookSection for this code cell.
        let sec_idx = match active_section {
            Some(idx) if !heading_changed_since_code => idx,
            _ => {
                let raw_heading = current_heading
                    .clone()
                    .unwrap_or_else(|| "Setup".to_string());
                let name = markdown::unique_section_name(&raw_heading, &mut used_names);
                let idx = sections.len();
                sections.push(SectionDraft {
                    name,
                    heading: raw_heading,
                    doc: current_md_doc.clone(),
                    start_line: next_vline,
                    end_line: next_vline,
                    code_sample: String::new(),
                });
                active_section = Some(idx);
                heading_changed_since_code = false;
                idx
            }
        };

        for line in &cell_lines {
            stitched.push_str(&sanitize_python_cell_line(line));
            stitched.push('\n');
            next_vline += 1;
        }
        // Blank separator line between cells so tree-sitter does not merge
        // indented blocks across cell boundaries.
        stitched.push('\n');
        next_vline += 1;

        let cell_end_vline = next_vline.saturating_sub(1);
        {
            let section = &mut sections[sec_idx];
            section.end_line = cell_end_vline;
            if section.code_sample.len() < 4096 {
                section.code_sample.push_str(&text);
                section.code_sample.push('\n');
            }
        }

        // Extract embedded cell outputs (plots + DataFrame tables).
        if let Some(outputs_val) = cell.get("outputs").and_then(Value::as_array) {
            let title_hint = outputs::extract_plot_title_hint(&text);
            outputs::extract_cell_outputs(
                outputs_val,
                cell_index,
                sec_idx,
                &sections[sec_idx],
                title_hint.as_deref(),
                &mut artifacts,
            );
        }
    }

    // Run stitched Python code through the standard Python extractor (which
    // also extracts AST-based dataset references and `sys.path` directories).
    let mut facts = if stitched.trim().is_empty() {
        FileFacts::default()
    } else {
        super::extract(Grammar::Python, &stitched)?
    };

    // Preserve a readable notebook-level doc summary from Markdown title/lead.
    facts.doc = match (notebook_title, notebook_summary) {
        (Some(title), Some(summary)) if !summary.eq_ignore_ascii_case(&title) => {
            Some(super::truncate(&format!("{title} — {summary}"), 300))
        }
        (Some(title), _) => Some(super::truncate(&title, 300)),
        (None, Some(summary)) => Some(super::truncate(&summary, 300)),
        (None, None) => facts.doc,
    };
    facts.loc = Some(next_vline.saturating_sub(1));

    // Append NotebookSection definitions and re-parent top-level refs & dataset
    // accesses whose virtual lines belong to each section.
    let sections_base = facts.defs.len();
    let mut section_def_indices: Vec<(u32, u32, usize)> = Vec::with_capacity(sections.len());
    for sec in sections {
        let stage = classify_stage(&sec.heading, &sec.code_sample);
        let def_idx = facts.defs.len();
        facts.defs.push(Def {
            name: sec.name,
            kind: DefKind::NotebookSection,
            parent: None,
            start_line: sec.start_line,
            end_line: sec.end_line,
            exported: true,
            default_export: false,
            signature: format!("[{}] {}", stage.label(), sec.heading),
            doc: sec.doc,
            owner: None,
            returns: None,
            stage: Some(stage),
        });
        section_def_indices.push((sec.start_line, sec.end_line, def_idx));
    }
    for item in &mut artifacts {
        item.section_def_index = item
            .section_def_index
            .map(|sec_idx| sections_base + sec_idx);
    }

    let section_for_line = |line: u32| -> Option<usize> {
        section_def_indices
            .iter()
            .find(|&&(start, end, _)| line >= start && line <= end)
            .map(|&(_, _, idx)| idx)
    };

    for r in &mut facts.refs {
        if r.in_def.is_none() {
            r.in_def = section_for_line(r.line);
        }
    }
    for dref in &mut facts.data_files {
        if dref.in_def.is_none() {
            dref.in_def = section_for_line(dref.line);
        }
    }

    Ok(NotebookExtraction {
        facts,
        stitched_python: stitched,
        artifacts,
    })
}

/// Joins an nbformat `source` or output data field (either a JSON string or an
/// array of strings) into one `String`.
pub(super) fn json_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => {
            let mut out = String::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push_str(s);
                }
            }
            out
        }
        _ => String::new(),
    }
}

/// Comments out IPython line/cell magics (`%...`, `%%...`) and shell escapes
/// (`!...`) while preserving indentation so Python parsing succeeds cleanly.
fn sanitize_python_cell_line(line: &str) -> String {
    let trimmed = line.trim_start();
    if trimmed.starts_with('%') || trimmed.starts_with('!') {
        let indent_len = line.len() - trimmed.len();
        format!("{}# {}", &line[..indent_len], trimmed)
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests;
