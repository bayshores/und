//! Markdown cell heading/paragraph parsing, concise section naming, and
//! analytical pipeline stage classification for Jupyter notebooks.

use std::collections::HashSet;

use crate::model::PipelineStage;

/// Extracts `(first_h1, last_section_heading, first_paragraph)` from a Markdown
/// cell. Recognizes `#`, `##`, and `###` headings outside fenced code blocks.
pub(super) fn parse_markdown_cell(text: &str) -> (Option<String>, Option<String>, Option<String>) {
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
        (!trimmed.is_empty()).then(|| crate::extract::truncate(trimmed, 240))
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

pub(super) fn unique_section_name(heading: &str, used: &mut HashSet<String>) -> String {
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

/// Precedence-ordered `(stage, heading_keywords, code_keywords)` rules for
/// `classify_stage`.
const STAGE_RULES: &[(PipelineStage, &[&str], &[&str])] = &[
    (
        PipelineStage::Clean,
        &[
            "clean",
            "wrangl",
            "preprocess",
            "tidy",
            "transform",
            "prepare",
            "feature engineer",
        ],
        &[
            "dropna",
            "fillna",
            "drop_duplicates",
            "to_csv(",
            "to_parquet(",
        ],
    ),
    (
        PipelineStage::Model,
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
    ),
    (
        PipelineStage::Explore,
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
        &[],
    ),
    (
        PipelineStage::Analyze,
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
        &[
            "scipy.stats",
            "ttest",
            "mannwhitney",
            "permutation",
            "anova",
            "chi2",
            "p_value",
        ],
    ),
    (
        PipelineStage::Results,
        &[
            "result",
            "conclusion",
            "discussion",
            "finding",
            "summary",
            "evaluation",
            "metrics",
        ],
        &[],
    ),
    (
        PipelineStage::Data,
        &[
            "data", "load", "fetch", "setup", "import", "ingest", "overview",
        ],
        &[
            "read_csv",
            "read_parquet",
            "read_feather",
            "read_excel",
            "read_sql",
            "load_dataset",
        ],
    ),
    (
        PipelineStage::Explore,
        &[],
        &["plt.", "sns.", "plotly", ".plot("],
    ),
];

/// Infers a general-purpose analytical pipeline stage from a section's
/// Markdown heading and Python code.
pub fn classify_stage(heading: &str, code: &str) -> PipelineStage {
    let h = heading.to_ascii_lowercase();
    let c = code.to_ascii_lowercase();
    for &(stage, heading_keys, code_keys) in STAGE_RULES {
        if has_any(&h, heading_keys) || has_any(&c, code_keys) {
            return stage;
        }
    }
    PipelineStage::Analyze
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}
