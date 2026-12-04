//! Extracts code structure, logical pipeline sections, dataset references,
//! and embedded visual outputs (plots and DataFrame tables) from Jupyter
//! Notebook (`.ipynb`, nbformat 4) JSON files.
//!
//! Code cells are stitched into one virtual Python source buffer (commenting
//! out IPython `%magic` and `!shell` lines while preserving a line map back
//! to `(cell_index, cell_line)`) and parsed through the existing Python
//! tree-sitter extractor so imports and calls into helper `.py` modules link
//! into the project graph just like regular Python files.

use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::lang::Grammar;
use crate::model::{DataAccess, DataFileRef, Def, DefKind, FileFacts};
use crate::screens::{
    caption as clean_caption, ArtifactKind, NotebookVisualInput, NotebookVisualPayload,
    TableSnapshot, FILE_LIMIT, MAX_TABLE_COLS, MAX_TABLE_ROWS,
};

/// Heuristic analytical pipeline stage inferred for a notebook section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipelineStage {
    Data,
    Clean,
    Explore,
    Analyze,
    Model,
    Results,
}

impl PipelineStage {
    pub fn as_str(self) -> &'static str {
        match self {
            PipelineStage::Data => "data",
            PipelineStage::Clean => "clean",
            PipelineStage::Explore => "explore",
            PipelineStage::Analyze => "analyze",
            PipelineStage::Model => "model",
            PipelineStage::Results => "results",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PipelineStage::Data => "Data",
            PipelineStage::Clean => "Clean",
            PipelineStage::Explore => "Explore",
            PipelineStage::Analyze => "Analyze",
            PipelineStage::Model => "Model",
            PipelineStage::Results => "Results",
        }
    }
}

/// Maps 1-based stitched virtual Python line numbers back to the original
/// notebook cell index and 1-based line inside that cell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VirtualLineMap {
    /// Index `v - 1` corresponds to virtual line `v` (1-based).
    entries: Vec<(usize, u32)>,
}

impl VirtualLineMap {
    pub fn push(&mut self, cell_index: usize, cell_line: u32) {
        self.entries.push((cell_index, cell_line));
    }

    /// Looks up `(cell_index, cell_line_1based)` for a 1-based virtual line.
    pub fn lookup(&self, virtual_line: u32) -> Option<(usize, u32)> {
        virtual_line
            .checked_sub(1)
            .and_then(|idx| self.entries.get(idx as usize).copied())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One extracted visual output (plot image or DataFrame table) bound to a
/// notebook section before it is associated with a specific file path.
#[derive(Debug, Clone)]
pub struct ExtractedNotebookArtifact {
    /// Section definition name inside the notebook (empty if none).
    pub section_name: String,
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
    pub line_map: VirtualLineMap,
    pub artifacts: Vec<ExtractedNotebookArtifact>,
}

impl NotebookExtraction {
    /// Converts extracted artifacts into `NotebookVisualInput` items ready for
    /// `screens::sync_notebook_visuals`, resolving each item's target node id
    /// against `notebook_path`.
    pub fn visual_inputs(&self, notebook_path: &str) -> Vec<NotebookVisualInput> {
        self.artifacts
            .iter()
            .map(|item| {
                let target_node = if item.section_name.is_empty() {
                    notebook_path.to_string()
                } else {
                    format!("{notebook_path}#{}", item.section_name)
                };
                NotebookVisualInput {
                    target_node,
                    kind: item.kind,
                    caption: item.caption.clone(),
                    cell_ref: format!("cell:{}:{}", item.cell_index, item.output_index),
                    payload: item.payload.clone(),
                }
            })
            .collect()
    }
}

struct SectionDraft {
    name: String,
    heading: String,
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
    let mut line_map = VirtualLineMap::default();
    let mut next_vline: u32 = 1;

    let mut sections: Vec<SectionDraft> = Vec::new();
    let mut used_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut active_section: Option<usize> = None;
    let mut heading_changed_since_code = true;

    let mut data_files: Vec<DataFileRef> = Vec::new();
    let mut artifacts: Vec<ExtractedNotebookArtifact> = Vec::new();

    for (cell_index, cell) in cells.iter().enumerate() {
        let cell_type = cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let text = json_text(cell.get("source"));

        if cell_type == "markdown" {
            let (first_h1, last_heading, first_para) = parse_markdown_cell(&text);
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
        let has_non_empty_code = cell_lines.iter().any(|l| !l.trim().is_empty());
        if !has_non_empty_code {
            continue;
        }

        // Open or continue the active NotebookSection for this code cell.
        let sec_idx = match active_section {
            Some(idx) if !heading_changed_since_code => idx,
            _ => {
                let raw_heading = current_heading
                    .clone()
                    .unwrap_or_else(|| "Setup".to_string());
                let name = unique_section_name(&raw_heading, &mut used_names);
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

        let cell_start_vline = next_vline;
        for (idx_in_cell, line) in cell_lines.iter().enumerate() {
            let sanitized = sanitize_python_cell_line(line);
            stitched.push_str(&sanitized);
            stitched.push('\n');
            line_map.push(cell_index, (idx_in_cell + 1) as u32);
            next_vline += 1;
        }
        // Blank separator line between cells so tree-sitter does not merge
        // indented blocks across cell boundaries.
        stitched.push('\n');
        line_map.push(cell_index, cell_lines.len().max(1) as u32);
        next_vline += 1;

        let cell_end_vline = next_vline.saturating_sub(1);
        let section = &mut sections[sec_idx];
        section.end_line = cell_end_vline;
        if section.code_sample.len() < 4096 {
            section.code_sample.push_str(&text);
            section.code_sample.push('\n');
        }
        let section_name = section.name.clone();
        let section_heading = section.heading.clone();

        // Detect dataset file reads/writes inside this cell.
        extract_data_file_refs(&text, cell_start_vline, &mut data_files);

        // Extract embedded cell outputs (plots + DataFrame tables).
        if let Some(outputs) = cell.get("outputs").and_then(Value::as_array) {
            let title_hint = extract_plot_title_hint(&text);
            extract_cell_outputs(
                outputs,
                cell_index,
                &section_name,
                &section_heading,
                title_hint.as_deref(),
                &mut artifacts,
            );
        }
    }

    // Run stitched Python code through the standard Python extractor.
    let mut facts = if stitched.trim().is_empty() {
        FileFacts::default()
    } else {
        super::extract(Grammar::Python, &stitched)?
    };

    // Preserve a readable notebook-level doc summary from Markdown title/lead.
    facts.doc = match (notebook_title, notebook_summary) {
        (Some(title), Some(summary)) if !summary.eq_ignore_ascii_case(&title) => {
            Some(truncate_text(&format!("{title} — {summary}"), 300))
        }
        (Some(title), _) => Some(truncate_text(&title, 300)),
        (None, Some(summary)) => Some(truncate_text(&summary, 300)),
        (None, None) => facts.doc,
    };
    facts.loc = Some(line_map.len() as u32);

    // Append NotebookSection definitions and re-parent top-level refs & dataset
    // accesses whose virtual lines belong to each section.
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
            stage: Some(stage.as_str().to_string()),
        });
        section_def_indices.push((sec.start_line, sec.end_line, def_idx));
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
    for dref in &mut data_files {
        if dref.in_def.is_none() {
            dref.in_def = section_for_line(dref.line);
        }
    }
    facts.data_files = data_files;
    facts.python_sys_paths = extract_sys_path_dirs(&stitched);

    Ok(NotebookExtraction {
        facts,
        line_map,
        artifacts,
    })
}

/// Joins an nbformat `source` or output data field (either a JSON string or an
/// array of strings) into one `String`.
fn json_text(value: Option<&Value>) -> String {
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

/// Extracts `(first_h1, last_section_heading, first_paragraph)` from a Markdown
/// cell. Recognizes `#`, `##`, and `###` headings outside fenced code blocks.
fn parse_markdown_cell(text: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut first_h1: Option<String> = None;
    let mut last_heading: Option<String> = None;
    let mut para_lines: Vec<String> = Vec::new();
    let mut in_fence = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((level, heading)) = parse_md_heading(trimmed) {
            if level == 1 && first_h1.is_none() {
                first_h1 = Some(heading.clone());
            }
            if level <= 3 {
                last_heading = Some(heading);
            }
            continue;
        }
        if trimmed.is_empty() {
            if !para_lines.is_empty() {
                break;
            }
            continue;
        }
        // Skip HTML comments, horizontal rules, and pure Markdown tables.
        if trimmed.starts_with("<!--")
            || trimmed.starts_with("---")
            || trimmed.starts_with("***")
            || trimmed.starts_with('|')
        {
            continue;
        }
        para_lines.push(strip_md_inline(trimmed));
        if para_lines.len() >= 3 {
            break;
        }
    }

    let first_para = if para_lines.is_empty() {
        None
    } else {
        let joined = para_lines.join(" ");
        let trimmed = joined.trim();
        (!trimmed.is_empty()).then(|| truncate_text(trimmed, 240))
    };

    (first_h1, last_heading, first_para)
}

fn parse_md_heading(line: &str) -> Option<(usize, String)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line[hashes..].trim();
    if rest.is_empty() {
        return None;
    }
    let clean = strip_md_inline(rest.trim_end_matches('#').trim());
    (!clean.is_empty()).then_some((hashes, clean))
}

fn strip_md_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' | '_' | '`' => {
                i += 1;
            }
            '[' => {
                // Keep link text inside `[text](url)`.
                if let Some(close) = chars[i + 1..].iter().position(|&c| c == ']') {
                    let close_idx = i + 1 + close;
                    if chars.get(close_idx + 1) == Some(&'(') {
                        if let Some(end_paren) =
                            chars[close_idx + 2..].iter().position(|&c| c == ')')
                        {
                            for &c in &chars[i + 1..close_idx] {
                                if !matches!(c, '*' | '_' | '`') {
                                    out.push(c);
                                }
                            }
                            i = close_idx + 2 + end_paren + 1;
                            continue;
                        }
                    }
                }
                out.push('[');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unique_section_name(heading: &str, used: &mut std::collections::HashSet<String>) -> String {
    let base = concise_section_name(heading);
    if used.insert(base.clone()) {
        return base;
    }
    for n in 2..=99 {
        let candidate = format!("{base} ({n})");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    format!("{base} ({})", used.len() + 1)
}

/// Produces a crisp, readable node name from a Markdown section heading
/// (at most 48 characters, avoiding `#` / control characters).
fn concise_section_name(heading: &str) -> String {
    let clean: String = heading
        .replace('#', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = clean.trim_end_matches(':').trim();
    if trimmed.is_empty() {
        return "Section".to_string();
    }
    if trimmed.chars().count() <= 48 {
        return trimmed.to_string();
    }
    // Try cutting at a word boundary within 48 chars.
    let mut out = String::new();
    for word in trimmed.split_whitespace() {
        if out.is_empty() {
            out.push_str(&word.chars().take(47).collect::<String>());
        } else if out.chars().count() + 1 + word.chars().count() <= 47 {
            out.push(' ');
            out.push_str(word);
        } else {
            break;
        }
    }
    out.push('…');
    out
}

/// Infers a general-purpose analytical pipeline stage from a section's
/// Markdown heading and Python code.
pub fn classify_stage(heading: &str, code: &str) -> PipelineStage {
    let h = heading.to_ascii_lowercase();
    let c = code.to_ascii_lowercase();

    if has_any(
        &h,
        &[
            "clean",
            "wrangl",
            "preprocess",
            "tidy",
            "transform",
            "prepare",
            "feature engineer",
        ],
    ) || has_any(
        &c,
        &[
            "dropna",
            "fillna",
            "drop_duplicates",
            "to_csv(",
            "to_parquet(",
        ],
    ) {
        return PipelineStage::Clean;
    }
    if has_any(
        &h,
        &[
            "model",
            "train",
            "predict",
            "regress",
            "classif",
            "pca",
            "cluster",
            "machine learning",
            "forecast",
            "neural",
        ],
    ) || has_any(
        &c,
        &[
            "sklearn",
            "statsmodels",
            "torch",
            "tensorflow",
            "xgboost",
            "lightgbm",
            "ols(",
            ".fit(",
            "pca(",
            "linearregression",
            "randomforest",
        ],
    ) {
        return PipelineStage::Model;
    }
    if has_any(
        &h,
        &[
            "eda",
            "explor",
            "visual",
            "distribut",
            "plot",
            "chart",
            "dataviz",
            "figure",
        ],
    ) {
        return PipelineStage::Explore;
    }
    if has_any(
        &h,
        &[
            "analy",
            "hypothesis",
            "infer",
            "test",
            "stat",
            "compar",
            "effect",
            "correlat",
            "question",
            "experiment",
        ],
    ) || has_any(
        &c,
        &[
            "scipy.stats",
            "ttest",
            "mannwhitney",
            "permutation",
            "anova",
            "chi2",
            "p_value",
        ],
    ) {
        return PipelineStage::Analyze;
    }
    if has_any(
        &h,
        &[
            "result",
            "conclusion",
            "discussion",
            "finding",
            "summary",
            "evaluation",
            "metrics",
        ],
    ) {
        return PipelineStage::Results;
    }
    if has_any(
        &h,
        &[
            "data", "load", "fetch", "setup", "import", "ingest", "overview",
        ],
    ) || has_any(
        &c,
        &[
            "read_csv",
            "read_parquet",
            "read_feather",
            "read_excel",
            "read_sql",
            "load_dataset",
        ],
    ) {
        return PipelineStage::Data;
    }
    if has_any(&c, &["plt.", "sns.", "plotly", ".plot("]) {
        return PipelineStage::Explore;
    }
    PipelineStage::Analyze
}

/// Detects local folders added to Python's module search path via
/// `sys.path.insert(..., "dir")` or `sys.path.append("dir")` (including
/// `Path("dir")` wrappers).
fn extract_sys_path_dirs(code: &str) -> Vec<String> {
    let mut dirs = Vec::new();
    for line in code.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || !trimmed.contains("sys.path.") {
            continue;
        }
        if !(trimmed.contains("sys.path.insert") || trimmed.contains("sys.path.append")) {
            continue;
        }
        for lit in extract_string_literals(trimmed) {
            let norm = normalize_data_path(&lit).trim_end_matches('/').to_string();
            if !norm.is_empty()
                && !norm.starts_with('/')
                && !norm.contains("..")
                && !dirs.contains(&norm)
            {
                dirs.push(norm);
            }
        }
    }
    dirs
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// Scans Python cell lines for dataset path literals passed to common data I/O
/// functions (`read_csv`, `to_csv`, `read_parquet`, `to_parquet`, `read_feather`,
/// `read_table`, `read_excel`, or quoted `.csv`/`.tsv`/`.parquet`/`.feather` paths).
fn extract_data_file_refs(code: &str, cell_start_vline: u32, out: &mut Vec<DataFileRef>) {
    let mut seen: std::collections::HashSet<(String, DataAccess)> =
        std::collections::HashSet::new();
    for (idx, line) in code.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let vline = cell_start_vline + idx as u32;
        let lower = trimmed.to_ascii_lowercase();
        let is_write = has_any(
            &lower,
            &[
                "to_csv",
                "to_parquet",
                "to_feather",
                "to_excel",
                "to_json",
                "write_csv",
                "write_parquet",
            ],
        );
        let is_read_call = has_any(
            &lower,
            &[
                "read_csv",
                "read_parquet",
                "read_feather",
                "read_table",
                "read_excel",
                "scan_csv",
                "scan_parquet",
            ],
        );
        for literal in extract_string_literals(trimmed) {
            let norm = normalize_data_path(&literal);
            let Some(ext) = norm.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()) else {
                continue;
            };
            let is_dataset_ext = matches!(ext.as_str(), "csv" | "tsv" | "parquet" | "feather");
            let is_raw_data_txt = ext == "txt" && (is_read_call || norm.contains("data/"));
            if !is_dataset_ext && !is_raw_data_txt {
                continue;
            }
            let access = if is_write {
                DataAccess::Write
            } else {
                DataAccess::Read
            };
            if seen.insert((norm.clone(), access)) {
                out.push(DataFileRef {
                    path: norm,
                    access,
                    line: vline,
                    in_def: None,
                });
            }
        }
    }
}

fn normalize_data_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    replaced.strip_prefix("./").unwrap_or(&replaced).to_string()
}

/// Extracts single- or double-quoted string literals from one line of Python.
fn extract_string_literals(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            if q == b'#' {
                break;
            }
            i += 1;
            continue;
        }
        // Skip triple-quote markers cleanly.
        if bytes.get(i + 1) == Some(&q) && bytes.get(i + 2) == Some(&q) {
            i += 3;
            continue;
        }
        let start = i + 1;
        i = start;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                let slice = &line[start..i];
                if !slice.is_empty() && !slice.contains('{') && !slice.contains('\n') {
                    out.push(slice.to_string());
                }
                i += 1;
                break;
            }
            i += 1;
        }
    }
    out
}

/// Looks for a `plt.title("...")`, `set_title("...")`, or `suptitle("...")`
/// call in a code cell to provide a meaningful automatic caption for its plot.
fn extract_plot_title_hint(code: &str) -> Option<String> {
    for line in code.lines() {
        let lower = line.to_ascii_lowercase();
        for marker in ["set_title(", "suptitle(", "plt.title("] {
            if let Some(pos) = lower.find(marker) {
                let rest = &line[pos + marker.len()..];
                if let Some(lit) = extract_string_literals(rest).into_iter().next() {
                    if let Some(clean) = clean_caption(&lit) {
                        return Some(clean);
                    }
                }
            }
        }
    }
    None
}

/// Extracts plot images (`image/png`, `image/jpeg`, `image/webp`) and tabular
/// outputs (`text/html` `<table>` and tabular `text/plain`) from a cell's
/// `outputs` array.
fn extract_cell_outputs(
    outputs: &[Value],
    cell_index: usize,
    section_name: &str,
    section_heading: &str,
    title_hint: Option<&str>,
    out: &mut Vec<ExtractedNotebookArtifact>,
) {
    let mut last_stream_line: Option<String> = None;

    for (output_index, output) in outputs.iter().enumerate() {
        let output_type = output
            .get("output_type")
            .and_then(Value::as_str)
            .unwrap_or_default();

        if output_type == "stream" {
            let text = json_text(output.get("text"));
            let line = text
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty() && l.len() <= 140);
            if let Some(line) = line {
                last_stream_line = clean_caption(line);
            }
            continue;
        }

        if !matches!(output_type, "display_data" | "execute_result") {
            continue;
        }
        let Some(data) = output.get("data").and_then(Value::as_object) else {
            continue;
        };

        // 1. Embedded raster plot/chart images (`image/png`, `image/jpeg`, `image/webp`).
        let mut extracted_image = false;
        for mime in ["image/png", "image/jpeg", "image/webp"] {
            if let Some(raw) = data.get(mime) {
                let b64 = json_text(Some(raw));
                if let Some(bytes) = decode_base64_bounded(&b64, FILE_LIMIT as usize) {
                    if !bytes.is_empty() {
                        let caption = title_hint
                            .and_then(clean_caption)
                            .or_else(|| last_stream_line.clone())
                            .or_else(|| clean_caption(section_heading));
                        out.push(ExtractedNotebookArtifact {
                            section_name: section_name.to_string(),
                            cell_index,
                            output_index,
                            kind: ArtifactKind::Plot,
                            caption,
                            payload: NotebookVisualPayload::Image(bytes),
                        });
                        extracted_image = true;
                        break;
                    }
                }
            }
        }

        // 2. HTML DataFrame table (`<table ...>`).
        let mut extracted_table = false;
        if let Some(html_val) = data.get("text/html") {
            let html = json_text(Some(html_val));
            if let Some(mut table) = parse_html_table(&html) {
                let cap = table
                    .caption
                    .clone()
                    .or_else(|| last_stream_line.clone())
                    .or_else(|| clean_caption(section_heading));
                table.caption = cap.clone();
                out.push(ExtractedNotebookArtifact {
                    section_name: section_name.to_string(),
                    cell_index,
                    output_index,
                    kind: ArtifactKind::Table,
                    caption: cap,
                    payload: NotebookVisualPayload::Table(table.bounded()),
                });
                extracted_table = true;
            }
        }

        // 3. Plain-text tabular fallback when neither an image nor HTML table was extracted.
        if !extracted_image && !extracted_table {
            if let Some(plain_val) = data.get("text/plain") {
                let plain = json_text(Some(plain_val));
                if let Some(mut table) = parse_plain_table(&plain) {
                    let cap = last_stream_line
                        .clone()
                        .or_else(|| clean_caption(section_heading));
                    table.caption = cap.clone();
                    out.push(ExtractedNotebookArtifact {
                        section_name: section_name.to_string(),
                        cell_index,
                        output_index,
                        kind: ArtifactKind::Table,
                        caption: cap,
                        payload: NotebookVisualPayload::Table(table.bounded()),
                    });
                }
            }
        }
    }
}

/// Parses the first `<table ...>...</table>` inside `html` (including pandas
/// `<table border="1" class="dataframe">` outputs with MultiIndex headers)
/// into a bounded `TableSnapshot`.
pub fn parse_html_table(html: &str) -> Option<TableSnapshot> {
    let lower = html.to_ascii_lowercase();
    let table_start = lower.find("<table")?;
    let table_end = lower[table_start..]
        .find("</table>")
        .map(|off| table_start + off + "</table>".len())
        .unwrap_or(html.len());
    let slice = &html[table_start..table_end];
    let slice_lower = &lower[table_start..table_end];

    let caption = extract_tag_inner(slice, slice_lower, "caption")
        .map(|s| strip_html_tags(&s))
        .and_then(|s| clean_caption(&s));

    let thead = extract_tag_inner(slice, slice_lower, "thead");
    let tbody = extract_tag_inner(slice, slice_lower, "tbody");

    let mut header_rows: Vec<Vec<String>> = Vec::new();
    if let Some(th) = thead {
        header_rows = extract_html_rows(&th, 4);
    }
    let body_rows: Vec<Vec<String>> = if let Some(tb) = tbody {
        extract_html_rows(&tb, MAX_TABLE_ROWS + 64)
    } else {
        let mut all_rows = extract_html_rows(slice, MAX_TABLE_ROWS + 64);
        if header_rows.is_empty() && all_rows.len() >= 2 {
            header_rows.push(all_rows.remove(0));
        }
        all_rows
    };

    // Merge multi-row pandas `<thead>` (e.g. column names on row 0, index
    // level names like `Side` / `Outcome` on row 1).
    let mut headers: Vec<String> = Vec::new();
    if let Some(first) = header_rows.first() {
        headers = first.clone();
        for extra in header_rows.iter().skip(1) {
            for (idx, cell) in extra.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                if idx >= headers.len() {
                    headers.resize(idx + 1, String::new());
                }
                if headers[idx].is_empty() {
                    headers[idx] = cell.clone();
                } else {
                    headers[idx] = format!("{} / {}", headers[idx], cell);
                }
            }
        }
    }

    let total_rows = body_rows.len();
    let total_cols = headers
        .len()
        .max(body_rows.iter().map(Vec::len).max().unwrap_or(0));
    if total_cols == 0 || (headers.is_empty() && body_rows.is_empty()) {
        return None;
    }

    // Fill blank leading index headers if pandas left them empty.
    if headers.len() < total_cols {
        headers.resize(total_cols, String::new());
    }
    for (idx, h) in headers.iter_mut().enumerate() {
        if h.is_empty() {
            *h = if idx == 0 {
                "Index".to_string()
            } else {
                format!("Col {}", idx + 1)
            };
        }
    }

    let capped_rows: Vec<Vec<String>> = body_rows
        .into_iter()
        .take(MAX_TABLE_ROWS)
        .map(|row| row.into_iter().take(MAX_TABLE_COLS).collect())
        .collect();
    let capped_headers: Vec<String> = headers.into_iter().take(MAX_TABLE_COLS).collect();

    Some(TableSnapshot {
        caption,
        headers: capped_headers,
        rows: capped_rows,
        total_rows,
        total_cols,
    })
}

fn extract_tag_inner(html: &str, lower: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = lower.find(&open)?;
    let open_end = lower[start..].find('>')? + start + 1;
    let end = lower[open_end..].find(&close)? + open_end;
    Some(html[open_end..end].to_string())
}

fn extract_html_rows(html: &str, max_rows: usize) -> Vec<Vec<String>> {
    let lower = html.to_ascii_lowercase();
    let mut rows = Vec::new();
    let mut pos = 0;
    while rows.len() < max_rows {
        let Some(tr_rel) = lower[pos..].find("<tr") else {
            break;
        };
        let tr_start = pos + tr_rel;
        let Some(open_end_rel) = lower[tr_start..].find('>') else {
            break;
        };
        let content_start = tr_start + open_end_rel + 1;
        let content_end = lower[content_start..]
            .find("</tr>")
            .map(|off| content_start + off)
            .unwrap_or(html.len());
        let row_html = &html[content_start..content_end];
        let cells = extract_html_cells(row_html, MAX_TABLE_COLS + 8);
        if !cells.is_empty() {
            rows.push(cells);
        }
        pos = (content_end + 5).min(html.len());
    }
    rows
}

fn extract_html_cells(row_html: &str, max_cols: usize) -> Vec<String> {
    let lower = row_html.to_ascii_lowercase();
    let mut cells = Vec::new();
    let mut pos = 0;
    while cells.len() < max_cols && pos < lower.len() {
        let next_th = lower[pos..].find("<th");
        let next_td = lower[pos..].find("<td");
        let (rel, close_tag) = match (next_th, next_td) {
            (Some(a), Some(b)) if a <= b => (a, "</th>"),
            (Some(_), Some(b)) => (b, "</td>"),
            (Some(a), None) => (a, "</th>"),
            (None, Some(b)) => (b, "</td>"),
            (None, None) => break,
        };
        let start = pos + rel;
        let Some(open_end_rel) = lower[start..].find('>') else {
            break;
        };
        let content_start = start + open_end_rel + 1;
        let content_end = lower[content_start..]
            .find(close_tag)
            .map(|off| content_start + off)
            .unwrap_or(row_html.len());
        cells.push(strip_html_tags(&row_html[content_start..content_end]));
        pos = (content_end + close_tag.len()).min(row_html.len());
    }
    cells
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = bytes[i..bytes.len().min(i + 12)]
                .iter()
                .position(|&b| b == b';')
            {
                let entity = &text[i + 1..i + semi];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" | "#39" | "#x27" => Some('\''),
                    "nbsp" => Some(' '),
                    num if num.starts_with("#x") || num.starts_with("#X") => {
                        u32::from_str_radix(&num[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    num if num.starts_with('#') => {
                        num[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += semi + 1;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Parses a plain-text pandas DataFrame representation (e.g. ending with
/// `[N rows x M columns]`) or Markdown/pipe table into a `TableSnapshot`.
pub fn parse_plain_table(plain: &str) -> Option<TableSnapshot> {
    let trimmed = plain.trim();
    if trimmed.is_empty() || trimmed.starts_with('<') {
        return None;
    }
    let mut lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.len() < 2 {
        return None;
    }

    // Check for pandas footer `[N rows x M columns]`.
    let mut declared_dims: Option<(usize, usize)> = None;
    if let Some(last) = lines.last() {
        let lt = last.trim();
        if lt.starts_with('[') && lt.ends_with("columns]") && lt.contains("rows x") {
            let inner = lt.trim_start_matches('[').trim_end_matches(']');
            let parts: Vec<&str> = inner.split_whitespace().collect();
            if parts.len() >= 5 {
                if let (Ok(r), Ok(c)) = (parts[0].parse::<usize>(), parts[3].parse::<usize>()) {
                    declared_dims = Some((r, c));
                    lines.pop();
                }
            }
        }
    }

    // Pipe-delimited table (`| a | b |`).
    let is_pipe_table = lines.iter().take(3).all(|l| l.trim().contains('|'));
    if is_pipe_table {
        let split_pipe = |line: &str| -> Vec<String> {
            line.trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect()
        };
        let headers = split_pipe(lines[0]);
        if headers.len() < 2 {
            return None;
        }
        let rows: Vec<Vec<String>> = lines
            .iter()
            .skip(1)
            .filter(|l| !l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
            .take(MAX_TABLE_ROWS)
            .map(|l| split_pipe(l).into_iter().take(MAX_TABLE_COLS).collect())
            .collect();
        if rows.is_empty() {
            return None;
        }
        let total_cols = headers.len();
        let total_rows = rows.len();
        return Some(TableSnapshot {
            caption: None,
            headers: headers.into_iter().take(MAX_TABLE_COLS).collect(),
            rows,
            total_rows,
            total_cols,
        });
    }

    // Only treat whitespace-aligned text as a table when pandas explicitly
    // marked `[N rows x M columns]` so ordinary printouts aren't misread.
    let (decl_rows, decl_cols) = declared_dims?;
    if lines.len() < 2 {
        return None;
    }
    let header_tokens: Vec<String> = lines[0].split_whitespace().map(str::to_string).collect();
    if header_tokens.is_empty() {
        return None;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in lines.iter().skip(1).take(MAX_TABLE_ROWS) {
        let toks: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        if toks.len() >= 2 {
            rows.push(toks.into_iter().take(MAX_TABLE_COLS).collect());
        }
    }
    if rows.is_empty() {
        return None;
    }
    let row_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut headers = header_tokens;
    if row_cols == headers.len() + 1 {
        headers.insert(0, "Index".to_string());
    }
    let total_cols = decl_cols.max(headers.len());
    Some(TableSnapshot {
        caption: None,
        headers: headers.into_iter().take(MAX_TABLE_COLS).collect(),
        rows,
        total_rows: decl_rows,
        total_cols,
    })
}

/// Decodes standard RFC 4648 base64 (ignoring ASCII whitespace) up to
/// `max_bytes`. Returns `None` on invalid characters or overflow.
pub(crate) fn decode_base64_bounded(input: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4).saturating_mul(3).min(max_bytes));
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad += 1;
            buf[count] = 0;
            count += 1;
        } else {
            if pad > 0 {
                return None;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            buf[count] = val;
            count += 1;
        }
        if count == 4 {
            let b0 = (buf[0] << 2) | (buf[1] >> 4);
            let b1 = (buf[1] << 4) | (buf[2] >> 2);
            let b2 = (buf[2] << 6) | buf[3];
            let emit = match pad {
                0 => 3,
                1 => 2,
                2 => 1,
                _ => return None,
            };
            if out.len() + emit > max_bytes {
                return None;
            }
            out.push(b0);
            if emit >= 2 {
                out.push(b1);
            }
            if emit == 3 {
                out.push(b2);
            }
            count = 0;
            pad = 0;
        }
    }
    if count != 0 {
        return None;
    }
    Some(out)
}

fn truncate_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(limit - 1).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_valid_and_rejects_corrupt() {
        assert_eq!(
            decode_base64_bounded("SGVsbG8g\nV29ybGQ=", 64).as_deref(),
            Some(b"Hello World".as_slice())
        );
        assert_eq!(decode_base64_bounded("!!!bad!!!", 64), None);
        assert_eq!(decode_base64_bounded("SGVsbG8=", 2), None);
    }

    #[test]
    fn parses_pandas_multiindex_html_table() {
        let html = r#"
        <div>
        <table border="1" class="dataframe">
          <thead>
            <tr><th></th><th></th><th>LeBron mean</th><th>Other stars</th></tr>
            <tr><th>Side</th><th>Outcome</th><th></th><th></th></tr>
          </thead>
          <tbody>
            <tr><th>Joined</th><th>Win %</th><td>+0.21</td><td>+0.08</td></tr>
            <tr><th>Left</th><th>Win %</th><td>-0.25</td><td>-0.06</td></tr>
          </tbody>
        </table>
        </div>"#;
        let table = parse_html_table(html).expect("html table");
        assert_eq!(
            table.headers,
            vec!["Side", "Outcome", "LeBron mean", "Other stars"]
        );
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0], vec!["Joined", "Win %", "+0.21", "+0.08"]);
        assert_eq!(table.total_rows, 2);
        assert_eq!(table.total_cols, 4);
    }

    #[test]
    fn parses_plain_pandas_dataframe_fallback() {
        let plain = "   team  wins\n0  CLE   61\n1  MIA   58\n\n[2 rows x 2 columns]";
        let table = parse_plain_table(plain).expect("plain table");
        assert_eq!(table.headers, vec!["Index", "team", "wins"]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.total_rows, 2);
    }

    #[test]
    fn extracts_sections_imports_dataset_refs_and_outputs() {
        // 1x1 transparent PNG in base64
        let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let nb = serde_json::json!({
            "nbformat": 4,
            "nbformat_minor": 4,
            "metadata": {},
            "cells": [
                {
                    "cell_type": "markdown",
                    "source": ["# NBA Analysis\n", "\n", "Checks whether superstar moves raise win percentage."]
                },
                {
                    "cell_type": "markdown",
                    "source": ["## Data Loading\n", "Reads the processed CSV tables."]
                },
                {
                    "cell_type": "code",
                    "source": [
                        "%matplotlib inline\n",
                        "import pandas as pd\n",
                        "import plots as pl\n",
                        "df = pd.read_csv('data/clean.csv')\n"
                    ],
                    "outputs": []
                },
                {
                    "cell_type": "markdown",
                    "source": ["### Q1: Win Percentage Comparison\n"]
                },
                {
                    "cell_type": "code",
                    "source": [
                        "plt.title('Win % by move')\n",
                        "pl.plot_moves(df)\n"
                    ],
                    "outputs": [
                        {
                            "output_type": "display_data",
                            "data": {
                                "image/png": tiny_png_b64,
                                "text/plain": "<Figure size 640x480>"
                            }
                        },
                        {
                            "output_type": "display_data",
                            "data": {
                                "text/html": "<table class=\"dataframe\"><thead><tr><th>Team</th><th>Delta</th></tr></thead><tbody><tr><td>MIA</td><td>+0.15</td></tr></tbody></table>"
                            }
                        }
                    ]
                }
            ]
        });

        let extracted = extract_notebook(&nb.to_string()).expect("extract notebook");
        assert!(extracted
            .facts
            .doc
            .as_deref()
            .is_some_and(|d| d.contains("NBA Analysis")));
        let sec_names: Vec<&str> = extracted
            .facts
            .defs
            .iter()
            .filter(|d| d.kind == DefKind::NotebookSection)
            .map(|d| d.name.as_str())
            .collect();
        assert_eq!(
            sec_names,
            vec!["Data Loading", "Q1: Win Percentage Comparison"]
        );
        assert!(extracted.facts.imports.iter().any(|i| i.source == "plots"));
        assert!(extracted
            .facts
            .data_files
            .iter()
            .any(|d| d.path == "data/clean.csv" && d.access == DataAccess::Read));
        assert_eq!(extracted.artifacts.len(), 2);
        assert_eq!(extracted.artifacts[0].kind, ArtifactKind::Plot);
        assert_eq!(
            extracted.artifacts[0].caption.as_deref(),
            Some("Win % by move")
        );
        assert_eq!(extracted.artifacts[1].kind, ArtifactKind::Table);
        // Line map maps virtual lines back to cell indices.
        assert_eq!(extracted.line_map.lookup(1), Some((2, 1)));
    }
}
