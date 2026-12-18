//! Bounded syntax-highlighted code / notebook cell snippet loading and well
//! rendering for the Visual Inspector Lightbox.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::UNIX_EPOCH;

use gpui::{
    div, px, rgb, rgba, AnyElement, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use und_core::extract::notebook::cell_source;

use crate::assets::FONT_MONO_FAMILY;
use crate::canvas::screens::LoadedScreen;
use crate::syntax::{highlight_source, HighlightedDocument};
use crate::theme::ThemeTokens;
use crate::views::glass::glass_code_well;
use crate::views::quiz_sheet::dedent_highlighted_line;
use crate::views::small_cache::SmallCache;

const MAX_SNIPPET_LINES: usize = 18;
const SNIPPET_LINE_MAX_CHARS: usize = 120;
const MAX_SNIPPET_CACHE: usize = 16;

/// One syntax-highlighted code or notebook cell snippet shown beside a visual.
#[derive(Clone, Debug)]
pub struct CodeSnippet {
    /// 1-based starting line number (1 for notebook cells).
    pub first_line: u32,
    /// Highlighted lines ready to render with theme syntax tokens.
    pub document: Rc<HighlightedDocument>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SnippetCacheKey {
    root: PathBuf,
    screen_id: i64,
    file: String,
    start_line: Option<u32>,
    end_line: Option<u32>,
    cell_ref: Option<String>,
    file_stamp: Option<(u64, u128)>,
}

thread_local! {
    static SNIPPET_CACHE: RefCell<SmallCache<SnippetCacheKey, Option<CodeSnippet>>> =
        RefCell::new(SmallCache::new(MAX_SNIPPET_CACHE));
}

fn file_stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = fs::metadata(path).ok()?;
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some((meta.len(), modified_ns))
}

/// Extracts the exact generating notebook cell (for `.ipynb` visuals with
/// `cell_ref`) or source function/file lines from disk and runs tree-sitter
/// syntax highlighting (memoized in a bounded per-thread cache so repaints and
/// Prev/Next lightbox navigation do zero I/O).
pub fn extract_code_snippet(project_root: &Path, screen: &LoadedScreen) -> Option<CodeSnippet> {
    let full_path = project_root.join(&screen.file);
    let key = SnippetCacheKey {
        root: project_root.to_path_buf(),
        screen_id: screen.id,
        file: screen.file.clone(),
        start_line: screen.start_line,
        end_line: screen.end_line,
        cell_ref: screen.cell_ref.clone(),
        file_stamp: file_stamp(&full_path),
    };
    SNIPPET_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_or_insert_with(key, || extract_code_snippet_uncached(&full_path, screen))
    })
}

fn extract_code_snippet_uncached(full_path: &Path, screen: &LoadedScreen) -> Option<CodeSnippet> {
    let raw = fs::read_to_string(full_path).ok()?; // perf-allow: runs only on bounded snippet cache miss

    if screen.file.ends_with(".ipynb") {
        if let Some((code, syntax_file)) = cell_source(&raw, screen.cell_index()) {
            let trimmed: String = code
                .lines()
                .take(MAX_SNIPPET_LINES)
                .collect::<Vec<_>>()
                .join("\n");
            if !trimmed.trim().is_empty() {
                return Some(CodeSnippet {
                    first_line: 1,
                    document: Rc::new(highlight_source(syntax_file, &trimmed)), // perf-allow: runs only on bounded snippet cache miss
                });
            }
        }
        return None;
    }

    let all_lines: Vec<&str> = raw.lines().collect();
    if all_lines.is_empty() {
        return None;
    }
    let start_1 = screen.start_line.unwrap_or(1).max(1) as usize;
    let start_idx = start_1.saturating_sub(1).min(all_lines.len() - 1);
    let end_1 = screen
        .end_line
        .map(|e| (e as usize).max(start_1))
        .unwrap_or(start_1 + MAX_SNIPPET_LINES - 1);
    let count = (end_1 - start_1 + 1).clamp(1, MAX_SNIPPET_LINES);
    let end_idx = (start_idx + count).min(all_lines.len());
    let slice = all_lines[start_idx..end_idx].join("\n");
    if slice.trim().is_empty() {
        return None;
    }
    Some(CodeSnippet {
        first_line: (start_idx + 1) as u32,
        document: Rc::new(highlight_source(&screen.file, &slice)), // perf-allow: runs only on bounded snippet cache miss
    })
}

pub(super) fn render_code_snippet_well(
    place: &str,
    snippet: Option<&CodeSnippet>,
    theme: &ThemeTokens,
) -> AnyElement {
    let mut well = glass_code_well(theme, Some(theme.accent_primary))
        .id("visual-lightbox-code")
        .debug_selector(|| "visual-lightbox-code".to_string())
        .flex()
        .flex_col()
        .child(
            div()
                .relative()
                .px(px(14.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .font_family(FONT_MONO_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .child(place.to_string()),
        );

    if let Some(snippet) = snippet {
        let min_indent = snippet
            .document
            .lines
            .iter()
            .filter(|l| !l.text.trim().is_empty())
            .map(|l| l.text.bytes().take_while(|&b| b == b' ').count())
            .min()
            .unwrap_or(0);
        let code_rows: Vec<AnyElement> = snippet
            .document
            .lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let line_no = snippet.first_line + i as u32;
                let dedented = dedent_highlighted_line(line, min_indent);
                let styled = dedented.styled_text_truncated(SNIPPET_LINE_MAX_CHARS, theme);
                div()
                    .min_w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(10.0))
                    .min_h(px(18.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(26.0))
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.text_muted))
                            .child(format!("{line_no:>3}")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.syntax_code))
                            .child(styled),
                    )
                    .into_any_element()
            })
            .collect();

        well = well.child(
            div()
                .id("visual-lightbox-code-scroll")
                .relative()
                .w_full()
                .max_h(px(230.0))
                .overflow_scroll() // perf-allow: strictly capped at MAX_SNIPPET_LINES (18)
                .px(px(12.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .children(code_rows),
        );
    }

    well.into_any_element()
}
