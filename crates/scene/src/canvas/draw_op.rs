//! Serializable `DrawOp` primitives, `Hit` targets, and `SceneFrame` produced by
//! `und-scene` and consumed by HTML5 `<canvas>` (`painter.js`) or GPUI.

use serde::{Deserialize, Serialize};

use crate::types::{Bounds, FontWeight, Hsla, Point};

/// A single window-independent drawing operation in painting order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DrawOp {
    /// Filled polygon with optional 1px stroke outline.
    Polygon {
        points: Vec<Point<f32>>,
        fill: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        edge: Option<String>,
    },
    /// Straight line segment.
    Line {
        from: Point<f32>,
        to: Point<f32>,
        width: f32,
        color: String,
    },
    /// Closed polyline ring (e.g. selection / focus highlight).
    Ring {
        points: Vec<Point<f32>>,
        width: f32,
        color: String,
    },
    /// Filled ellipse (e.g. traveling bridge light, anchor dot, shadow).
    Ellipse {
        center: Point<f32>,
        rx: f32,
        ry: f32,
        color: String,
    },
    /// Rounded rectangle with fill and optional border (tags, badges, pills).
    Rect {
        bounds: Bounds<f32>,
        radius: f32,
        fill: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        border: Option<String>,
    },
    /// Single-line text with optional contrast halo rim.
    Text {
        text: String,
        at: Point<f32>,
        size: f32,
        line_height: f32,
        color: String,
        weight: f32,
        mono: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        halo: Option<String>,
        #[serde(default)]
        align_center: bool,
    },
    /// Syntax-highlighted multi-color text run.
    StyledLine {
        text: String,
        runs: Vec<(usize, String)>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        bold_runs: Vec<bool>,
        at: Point<f32>,
        size: f32,
        line_height: f32,
        weight: f32,
        mono: bool,
        #[serde(default)]
        align_center: bool,
    },
    /// Framed screenshot or icon image.
    Image {
        bounds: Bounds<f32>,
        radius: f32,
        alpha: f32,
        url: String,
    },
}

impl DrawOp {
    pub fn polygon(points: Vec<Point<f32>>, fill: Hsla, edge: Option<Hsla>) -> Self {
        Self::Polygon {
            points,
            fill: fill.to_css_rgba(),
            edge: edge.map(|c| c.to_css_rgba()),
        }
    }

    pub fn line(from: Point<f32>, to: Point<f32>, width: f32, color: Hsla) -> Self {
        Self::Line {
            from,
            to,
            width,
            color: color.to_css_rgba(),
        }
    }

    pub fn ring(points: Vec<Point<f32>>, width: f32, color: Hsla) -> Self {
        Self::Ring {
            points,
            width,
            color: color.to_css_rgba(),
        }
    }

    pub fn ellipse(center: Point<f32>, rx: f32, ry: f32, color: Hsla) -> Self {
        Self::Ellipse {
            center,
            rx,
            ry,
            color: color.to_css_rgba(),
        }
    }

    pub fn rect(bounds: Bounds<f32>, radius: f32, fill: Hsla, border: Option<Hsla>) -> Self {
        Self::Rect {
            bounds,
            radius,
            fill: fill.to_css_rgba(),
            border: border.map(|c| c.to_css_rgba()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(
        text: impl Into<String>,
        at: Point<f32>,
        size: f32,
        line_height: f32,
        color: Hsla,
        weight: FontWeight,
        mono: bool,
        halo: Option<Hsla>,
        align_center: bool,
    ) -> Self {
        Self::Text {
            text: text.into(),
            at,
            size,
            line_height,
            color: color.to_css_rgba(),
            weight: weight.0,
            mono,
            halo: halo.map(|c| c.to_css_rgba()),
            align_center,
        }
    }
}

/// Interactive hit-target on the 3D canvas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HitTarget {
    Block {
        ground: usize,
        slab: usize,
        block: usize,
        file: String,
        symbol: String,
        line: u32,
    },
    Bridge {
        index: usize,
        method: String,
        path: String,
        from_file: String,
        from_line: u32,
        to_file: String,
        to_line: u32,
    },
    Feature {
        ground: usize,
        feature_index: usize,
        name: String,
    },
    QuizChoice {
        choice_index: usize,
        label: String,
    },
    Screen {
        screen_id: i64,
        file: String,
        symbol: String,
    },
}

/// Hit region for pointer testing (top-most wins).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitRegion {
    pub target: HitTarget,
    pub bounds: Bounds<f32>,
}

/// Pointer cursor hint for the host canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorKind {
    #[default]
    Default,
    Pointer,
    Grab,
    Grabbing,
}

/// A styled span in the top headline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadlinePiece {
    pub text: String,
    pub color: String,
    pub bold: bool,
}

/// Complete compiled frame ready to paint on HTML5 `<canvas>` or GPUI.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneFrame {
    pub width: f32,
    pub height: f32,
    pub bg: String,
    pub dot: String,
    pub headline: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headline_pieces: Vec<HeadlinePiece>,
    pub subtitle: Option<String>,
    pub ops: Vec<DrawOp>,
    pub hits: Vec<HitRegion>,
    pub cursor: CursorKind,
    pub needs_anim_frame: bool,
    pub stats: SceneStats,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SceneStats {
    pub grounds: usize,
    pub slabs: usize,
    pub blocks: usize,
    pub bridges: usize,
    pub layout: String,
}
