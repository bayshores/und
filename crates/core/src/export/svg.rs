//! SVG export: a compact, README-ready picture of the project's parts.

use std::collections::BTreeMap;

use crate::export::{count, escape_xml, layer_color};
use crate::view::{GraphIndex, ViewNode};

const FILES_SHOWN: usize = 3;
const BOX_W: f64 = 244.0;
const CARD_PAD_X: f64 = 16.0;
const INNER_W: f64 = BOX_W - 2.0 * CARD_PAD_X;
// The layout measures `x` in box widths (with `GAP = 0.4` between cards).
const UNIT: f64 = BOX_W;
const PAD: f64 = 36.0;
const HEADER: f64 = 78.0;
const TIP: f64 = 9.0;
const TITLE_FONT: f64 = 14.5;
const TITLE_LINE_H: f64 = 18.0;
const FILE_FONT: f64 = 11.5;

/// Conservative rendered width estimate in pixels for proportional sans-serif
/// text, so titles and labels never run past their card border in any browser
/// or SVG renderer.
pub(crate) fn text_width_px(text: &str, font_size: f64, bold: bool) -> f64 {
    let sum: f64 = text
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | 't' | 'f' | 'r' | 'I' | '1' | '.' | ',' | ':' | ';' | '!' | '|'
            | '\'' | '(' | ')' => 0.36,
            ' ' | '-' | '/' => 0.38,
            'm' | 'w' | 'M' | 'W' | '@' | '%' | '&' | '…' => 0.90,
            c if c.is_ascii_uppercase() => 0.72,
            _ => 0.59,
        })
        .sum();
    sum * font_size * if bold { 1.07 } else { 1.0 }
}

/// Truncate proportional text cleanly with `…` so its estimated rendered width
/// never exceeds `max_width`.
fn truncate_proportional(text: &str, max_width: f64, font_size: f64, bold: bool) -> String {
    if text_width_px(text, font_size, bold) <= max_width {
        return text.to_string();
    }
    let ellipsis_w = text_width_px("…", font_size, bold);
    let budget = (max_width - ellipsis_w).max(0.0);
    let mut out = String::new();
    for ch in text.chars() {
        let mut next = out.clone();
        next.push(ch);
        if text_width_px(&next, font_size, bold) > budget {
            break;
        }
        out = next;
    }
    while out.ends_with([' ', '-', '/', '(']) && out.len() > 1 {
        out.pop();
    }
    out.push('…');
    out
}

/// Wrap a card title onto 1 or 2 lines, keeping every line strictly inside
/// `max_width`. Short titles stay untouched on a single line.
pub(crate) fn wrap_svg_title(label: &str, max_width: f64, font_size: f64) -> Vec<String> {
    let trimmed = label.trim();
    if text_width_px(trimmed, font_size, true) <= max_width {
        return vec![trimmed.to_string()];
    }

    // Prefer splitting cleanly before a parenthesized folder/package suffix,
    // such as "Library (understand-anything-plugin)".
    if let Some(paren_at) = trimmed.find(" (") {
        let head = trimmed[..paren_at].trim_end();
        let tail = trimmed[paren_at + 1..].trim_start();
        if !head.is_empty() && text_width_px(head, font_size, true) <= max_width {
            return vec![
                head.to_string(),
                truncate_proportional(tail, max_width, font_size, true),
            ];
        }
    }

    // Otherwise find the rightmost natural break point whose prefix fits.
    let mut best_break: Option<(usize, usize)> = None;
    let mut last_fit = 0usize;
    for (byte_idx, ch) in trimmed.char_indices() {
        let end = byte_idx + ch.len_utf8();
        let prefix = trimmed[..end].trim_end();
        if text_width_px(prefix, font_size, true) <= max_width {
            last_fit = end;
            if ch == ' ' {
                best_break = Some((byte_idx, end));
            } else if matches!(ch, '/' | '-' | '_') && byte_idx > 0 {
                best_break = Some((end, end));
            }
        } else {
            break;
        }
    }

    let (line1_end, rest_start) = match best_break {
        Some((l1, r)) if l1 > 0 => (l1, r),
        _ => (last_fit.max(1), last_fit.max(1)),
    };
    let line1 = trimmed[..line1_end].trim_end().to_string();
    let rest = trimmed[rest_start..].trim_start();
    if rest.is_empty() {
        return vec![truncate_proportional(&line1, max_width, font_size, true)];
    }
    let line2 = truncate_proportional(rest, max_width, font_size, true);
    vec![line1, line2]
}

/// Truncate a monospace file name to fit within `max_width`.
fn truncate_mono(text: &str, max_width: f64, font_size: f64) -> String {
    let char_w = font_size * 0.62;
    let max_chars = (max_width / char_w).floor().max(4.0) as usize;
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        text.chars()
            .take(max_chars.saturating_sub(1))
            .chain(['…'])
            .collect()
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn overlaps(&self, other: &Rect, margin: f64) -> bool {
        self.x - margin < other.x + other.w
            && self.x + self.w + margin > other.x
            && self.y - margin < other.y + other.h
            && self.y + self.h + margin > other.y
    }
}

fn cubic_point(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    t: f64,
) -> (f64, f64) {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    let x = uu * u * p0.0 + 3.0 * uu * t * p1.0 + 3.0 * u * tt * p2.0 + tt * t * p3.0;
    let y = uu * u * p0.1 + 3.0 * uu * t * p1.1 + 3.0 * u * tt * p2.1 + tt * t * p3.1;
    (x, y)
}

impl GraphIndex {
    /// The layers of the project as a picture. It carries its own
    /// background and both a light and a dark set of colors, so it reads
    /// well on any page.
    pub fn svg(&self, name: &str) -> String {
        let overview = self.top_picture(FILES_SHOWN);
        let nodes = &overview.view.nodes;

        let wrapped_titles: Vec<Vec<String>> = nodes
            .iter()
            .map(|node| wrap_svg_title(&node.label, INNER_W, TITLE_FONT))
            .collect();
        let max_title_lines = wrapped_titles
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(1)
            .max(1);
        let most_files = nodes
            .iter()
            .map(|node| overview.key_files.get(&node.id).map_or(0, Vec::len))
            .max()
            .unwrap_or(0);
        let extra_title_h = (max_title_lines - 1) as f64 * TITLE_LINE_H;
        let box_h = 60.0 + extra_title_h + 16.0 * most_files as f64;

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

        let title = format!("Map of {name}");
        let subtitle = format!(
            "{} in {}. An arrow from A to B means A uses B.",
            count(overview.files, "file"),
            count(nodes.len(), "part")
        );
        let header_need = text_width_px(&title, 20.0, true)
            .max(text_width_px(&subtitle, 13.0, false))
            + 2.0 * PAD;

        // Rows are spaced for the tallest box plus clear space for arrow pills.
        let row_pitch = box_h + 76.0;
        let content_w = (max_x - min_x) * UNIT + BOX_W;
        let width = (content_w + 2.0 * PAD).max(header_need).max(560.0);
        let height = HEADER + rows.len().saturating_sub(1) as f64 * row_pitch + box_h + PAD;
        let left = (width - content_w) / 2.0;

        // The top-left corner of a node's box.
        let corner = |node: &ViewNode| {
            (
                left + (node.x - min_x) * UNIT,
                HEADER + row_of(node.y) * row_pitch,
            )
        };
        let by_id: BTreeMap<&str, &ViewNode> =
            nodes.iter().map(|node| (node.id.as_str(), node)).collect();
        let card_rects: Vec<Rect> = nodes
            .iter()
            .map(|node| {
                let (x, y) = corner(node);
                Rect {
                    x,
                    y,
                    w: BOX_W,
                    h: box_h,
                }
            })
            .collect();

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
             .link{fill:none;stroke:#7b8a8f}.tip{fill:#7b8a8f}\n\
             .pill{fill:#f4f6f2;stroke:#c5cec7;stroke-width:1}.num{fill:#3c4a4f}\n\
             @media (prefers-color-scheme:dark){\n\
             .bg{fill:#171e22}.card{fill:#212a2f;stroke:#3d4c53}.ink{fill:#e7ece8}.soft{fill:#a0adae}\n\
             .link{stroke:#7f9099}.tip{fill:#7f9099}\n\
             .pill{fill:#171e22;stroke:#3d4c53}.num{fill:#d4dcd8}\n\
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

        // Arrows first, so the boxes are drawn over their ends; arrow count pills
        // are collected and drawn on top without overlapping cards or each other.
        let mut labels = String::new();
        let mut placed_pills: Vec<Rect> = Vec::new();
        for edge in &overview.view.edges {
            let (Some(src), Some(dst)) =
                (by_id.get(edge.src.as_str()), by_id.get(edge.dst.as_str()))
            else {
                continue;
            };
            let ((sx, sy), (dx, dy)) = (corner(src), corner(dst));
            let thickness = 1.4 + (edge.count as f64).log2().clamp(0.0, 5.0) * 0.45;
            let number = if edge.back_count > 0 {
                format!("{}, {} back", edge.count, edge.back_count)
            } else {
                edge.count.to_string()
            };
            let pill_w = (text_width_px(&number, 11.5, true) + 14.0).max(24.0);
            let pill_h = 18.0;

            let (path, tip, candidates): (String, String, Vec<(f64, f64)>) =
                if (dst.y - src.y).abs() < 0.01 {
                    let forward = dx > sx;
                    let (x1, x2) = if forward {
                        (sx + BOX_W, dx - TIP)
                    } else {
                        (sx, dx + BOX_W + TIP)
                    };
                    let y = sy + box_h / 2.0 + if forward { -10.0 } else { 10.0 };
                    let end = if forward { x2 + TIP } else { x2 - TIP };
                    let mut cands = Vec::new();
                    for dy_off in [0.0, -16.0, 16.0, -30.0, 30.0] {
                        for t in [0.5, 0.38, 0.62] {
                            cands.push((x1 + (x2 - x1) * t, y + dy_off));
                        }
                    }
                    (
                        format!("M{x1:.1},{y:.1} L{x2:.1},{y:.1}"),
                        format!(
                            "M{x2:.1},{:.1} L{x2:.1},{:.1} L{end:.1},{y:.1} z",
                            y - 5.0,
                            y + 5.0
                        ),
                        cands,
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
                    let p0 = (x1, y1);
                    let p1 = (x1, bend);
                    let p2 = (x2, bend);
                    let p3 = (x2, y2);
                    let mut cands = Vec::new();
                    for t in [0.5, 0.38, 0.62, 0.28, 0.72, 0.44, 0.56] {
                        let (bx, by) = cubic_point(p0, p1, p2, p3, t);
                        for dx_off in [0.0, 22.0, -22.0, 44.0, -44.0] {
                            cands.push((bx + dx_off, by));
                        }
                    }
                    (
                        format!(
                            "M{x1:.1},{y1:.1} C{x1:.1},{bend:.1} {x2:.1},{bend:.1} {x2:.1},{y2:.1}"
                        ),
                        format!(
                            "M{:.1},{y2:.1} L{:.1},{y2:.1} L{x2:.1},{end:.1} z",
                            x2 - 5.0,
                            x2 + 5.0
                        ),
                        cands,
                    )
                };

            svg.push_str(&format!(
                "<path class=\"link\" d=\"{path}\" stroke-width=\"{thickness:.1}\"/><path class=\"tip\" d=\"{tip}\"/>\n"
            ));

            // Pick the first candidate pill position that stays inside the SVG
            // and clear of every card and every already-placed pill.
            let mut chosen = candidates[0];
            for &(cx, cy) in &candidates {
                let rect = Rect {
                    x: cx - pill_w / 2.0,
                    y: cy - pill_h / 2.0,
                    w: pill_w,
                    h: pill_h,
                };
                let inside_canvas = rect.x >= 6.0
                    && rect.x + rect.w <= width - 6.0
                    && rect.y >= HEADER - 4.0
                    && rect.y + rect.h <= height - 6.0;
                let hits_card = card_rects.iter().any(|card| rect.overlaps(card, 4.0));
                let hits_pill = placed_pills.iter().any(|pill| rect.overlaps(pill, 4.0));
                if inside_canvas && !hits_card && !hits_pill {
                    chosen = (cx, cy);
                    break;
                }
            }
            let pill_rect = Rect {
                x: (chosen.0 - pill_w / 2.0).clamp(6.0, (width - pill_w - 6.0).max(6.0)),
                y: (chosen.1 - pill_h / 2.0)
                    .clamp(HEADER - 4.0, (height - pill_h - 6.0).max(HEADER - 4.0)),
                w: pill_w,
                h: pill_h,
            };
            placed_pills.push(pill_rect);
            let label_cx = pill_rect.x + pill_rect.w / 2.0;
            let label_y = pill_rect.y + pill_rect.h / 2.0 + 4.0;
            labels.push_str(&format!(
                "<rect class=\"pill\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"9\"/>\n\
                 <text class=\"num\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"11.5\" font-weight=\"600\" text-anchor=\"middle\">{}</text>\n",
                pill_rect.x,
                pill_rect.y,
                pill_rect.w,
                pill_rect.h,
                label_cx,
                label_y,
                escape_xml(&number)
            ));
        }

        for (idx, node) in nodes.iter().enumerate() {
            let (x, y) = corner(node);
            let layer_id = node.id.trim_start_matches("layer:");
            let title_lines = &wrapped_titles[idx];
            svg.push_str(&format!(
                "<g class=\"part-card\" data-card-x=\"{x:.1}\" data-card-w=\"{BOX_W:.1}\">\n\
                 <title>{}</title>\n\
                 <rect class=\"card\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{BOX_W}\" height=\"{box_h}\" rx=\"10\" stroke-width=\"1.5\"/>\n\
                 <path d=\"M{:.1},{:.1} v-1 a9,9 0 0 1 9,-9 h{:.1} a9,9 0 0 1 9,9 v1 z\" fill=\"{}\"/>\n",
                escape_xml(&node.label),
                x + 0.75,
                y + 10.0,
                BOX_W - 19.5,
                layer_color(layer_id),
            ));
            for (line_idx, line) in title_lines.iter().enumerate() {
                svg.push_str(&format!(
                    "<text class=\"ink\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"{TITLE_FONT}\" font-weight=\"650\">{}</text>\n",
                    x + CARD_PAD_X,
                    y + 32.0 + line_idx as f64 * TITLE_LINE_H,
                    escape_xml(line),
                ));
            }
            let count_y = y + 32.0 + (title_lines.len() - 1) as f64 * TITLE_LINE_H + 18.0;
            svg.push_str(&format!(
                "<text class=\"soft\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"12.5\">{}</text>\n",
                x + CARD_PAD_X,
                count_y,
                count(node.weight, "file"),
            ));
            let files_start_y = count_y + 20.0;
            for (line, file) in overview
                .key_files
                .get(&node.id)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let shown = truncate_mono(file, INNER_W, FILE_FONT);
                svg.push_str(&format!(
                    "<text class=\"soft\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"{FILE_FONT}\" font-family=\"ui-monospace,SFMono-Regular,Menlo,Consolas,monospace\">{}</text>\n",
                    x + CARD_PAD_X,
                    files_start_y + 16.0 * line as f64,
                    escape_xml(&shown)
                ));
            }
            svg.push_str("</g>\n");
        }
        svg.push_str(&labels);
        svg.push_str("</svg>\n");
        svg
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::{count_lines, extract};
    use crate::lang::{classify, FileClass};
    use crate::model::{Graph, GroupName};
    use crate::resolve::{build_graph, ProjectFile};

    #[test]
    fn long_svg_titles_wrap_and_stay_inside_card_box() {
        let samples = [
            "Library (understand-anything-plugin)",
            "Command-line tool (understand-anything-plugin/packages/viewer)",
            "VeryLongUnbrokenPackageIdentifierNameWithoutAnySpacesAtAll",
            "Server",
        ];
        for sample in samples {
            let lines = wrap_svg_title(sample, INNER_W, TITLE_FONT);
            assert!(
                !lines.is_empty() && lines.len() <= 2,
                "{sample} -> {lines:?}"
            );
            for line in &lines {
                let width = text_width_px(line, TITLE_FONT, true);
                assert!(
                    width <= INNER_W + 0.5,
                    "line {line:?} from {sample:?} overflows card inner width {INNER_W} (got {width:.1})"
                );
            }
        }
    }

    #[test]
    fn svg_export_keeps_long_part_titles_inside_cards_and_svg_bounds() {
        let mut files: Vec<ProjectFile> = [
            (
                "understand-anything-plugin/packages/core/src/index.ts",
                "export function buildGraph() { return 1; }\n",
            ),
            (
                "understand-anything-plugin/packages/viewer/src/cli.ts",
                "import { buildGraph } from \"../../core/src/index\";\nexport function runViewer() { return buildGraph(); }\n",
            ),
            (
                "understand-anything-plugin/packages/dashboard/src/app.ts",
                "import { runViewer } from \"../../viewer/src/cli\";\nexport function mountDashboard() { return runViewer(); }\n",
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
        let mut graph: Graph = build_graph(Path::new("/does/not/exist"), &files).graph;
        let preliminary = GraphIndex::new(graph.clone());
        let long_names = [
            "Library (understand-anything-plugin)",
            "Command-line tool (understand-anything-plugin/packages/viewer)",
            "Web application (understand-anything-plugin/packages/dashboard)",
        ];
        for (part, long_name) in preliminary.parts().iter().zip(long_names) {
            graph.group_names.insert(
                format!("part:{}", part.id),
                GroupName {
                    name: long_name.to_string(),
                    about: None,
                },
            );
        }
        let index = GraphIndex::new(graph);
        let svg = index.svg("Understand-Anything");
        let doc = roxmltree::Document::parse(&svg).expect("valid SVG");
        let svg_w: f64 = doc
            .root_element()
            .attribute("width")
            .unwrap()
            .parse()
            .unwrap();

        let mut card_count = 0usize;
        for group in doc
            .descendants()
            .filter(|n| n.tag_name().name() == "g" && n.attribute("class") == Some("part-card"))
        {
            card_count += 1;
            let card_x: f64 = group.attribute("data-card-x").unwrap().parse().unwrap();
            let card_w: f64 = group.attribute("data-card-w").unwrap().parse().unwrap();
            assert!(
                card_x >= 0.0 && card_x + card_w <= svg_w,
                "card [{card_x}, {}] exceeds SVG width {svg_w}",
                card_x + card_w
            );
            for text in group
                .descendants()
                .filter(|n| n.tag_name().name() == "text")
            {
                let tx: f64 = text.attribute("x").unwrap().parse().unwrap();
                let font_size: f64 = text.attribute("font-size").unwrap().parse().unwrap();
                let bold = text.attribute("font-weight").is_some();
                let content = text.text().unwrap_or("");
                let est_w = if text
                    .attribute("font-family")
                    .is_some_and(|ff| ff.contains("monospace"))
                {
                    content.chars().count() as f64 * font_size * 0.62
                } else {
                    text_width_px(content, font_size, bold)
                };
                assert!(
                    tx + est_w <= card_x + card_w - 4.0,
                    "SVG text {content:?} (x={tx}, w={est_w:.1}) overflows card right edge {:.1}",
                    card_x + card_w
                );
            }
        }
        assert!(card_count > 0, "expected at least one part card");
    }
}
