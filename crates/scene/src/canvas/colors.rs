//! Exact 3D box face shading and palette derivation matching Desktop's
//! `parts_frame.rs::PartsColors` 1:1 across all 6 built-in + custom themes.

use und_core::layout_parts::GroundSide;

use crate::theme::{ThemeMode, ThemeTokens};
use crate::types::{rgb, Hsla, Rgba};

/// The colors of a 3D box's three visible faces and its edge lines.
#[derive(Clone, Copy, Debug)]
pub struct Faces {
    pub top: Hsla,
    /// Side across the z axis (71% lightness on dark themes).
    pub left: Hsla,
    /// Side across the x axis (57% lightness on dark themes).
    pub right: Hsla,
    pub edge: Hsla,
}

#[derive(Clone, Copy, Debug)]
pub struct PartsColors {
    pub mode: ThemeMode,
    pub canvas: Hsla,
    pub canvas_dot: Hsla,
    pub text: Hsla,
    pub text_quiet: Hsla,
    pub accent: Hsla,
    pub web_app: Hsla,
    pub server: Hsla,
    pub bridge_word: Hsla,
    pub warning: Hsla,
    pub claim: Hsla,
    pub ground: Faces,
    pub slab: Faces,
    pub sends: Faces,
    pub answers: Faces,
    pub bridge: Faces,
    pub tag_fill: Hsla,
    pub tag_edge: Hsla,
    pub note_line: Hsla,
    pub light: Hsla,
    pub white: Hsla,
    pub success: Hsla,
    pub danger: Hsla,
    pub diff_added: Hsla,
    pub diff_deleted: Hsla,
}

#[inline]
pub fn color(value: u32) -> Hsla {
    rgb(value).into()
}

/// `share` of the way from `a` to `b`, mixed linearly in RGBA space.
pub fn mix(a: Hsla, b: Hsla, share: f32) -> Hsla {
    let (p, q) = (Rgba::from(a), Rgba::from(b));
    let k = share.clamp(0.0, 1.0);
    Rgba {
        r: p.r + (q.r - p.r) * k,
        g: p.g + (q.g - p.g) * k,
        b: p.b + (q.b - p.b) * k,
        a: p.a + (q.a - p.a) * k,
    }
    .into()
}

/// Exact face shading formula from Desktop `parts_frame.rs`.
pub fn faces_of(base: Hsla, lift: f32, mode: ThemeMode) -> Faces {
    let tone = |share: f32| -> Hsla {
        let lightness = match mode {
            ThemeMode::Dark => base.l * lift * share,
            ThemeMode::Light => {
                (base.l + (1.0 - base.l) * (1.0 - lift) * 0.8) * (0.7 + 0.3 * share)
            }
        };
        Hsla {
            h: base.h,
            s: base.s * 0.55,
            l: lightness.clamp(0.0, 1.0),
            a: 1.0,
        }
    };
    let edge = match mode {
        ThemeMode::Dark => Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.03 + 0.12 * lift.min(1.0),
        },
        ThemeMode::Light => Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.0,
            a: 0.06 + 0.12 * lift.min(1.0),
        },
    };
    Faces {
        top: tone(1.0),
        left: tone(0.71),
        right: tone(0.57),
        edge,
    }
}

pub fn brighten(faces: Faces, share: f32) -> Faces {
    if share <= 0.0 {
        return faces;
    }
    let white = color(0xFFFFFF);
    Faces {
        top: mix(faces.top, white, share),
        left: mix(faces.left, white, share),
        right: mix(faces.right, white, share),
        edge: faces.edge,
    }
}

pub fn faded(faces: Faces, alpha: f32) -> Faces {
    Faces {
        top: faces.top.opacity(alpha),
        left: faces.left.opacity(alpha),
        right: faces.right.opacity(alpha),
        edge: faces.edge.opacity(alpha),
    }
}

impl PartsColors {
    pub fn of(theme: &ThemeTokens) -> Self {
        let mode = theme.mode;
        let canvas = color(theme.canvas_bg);
        let text = color(theme.text_primary);
        let web_app = color(theme.accent_web_app);
        let server = color(theme.accent_server);
        let bridge_word = color(theme.accent_bridge);
        let white = color(0xFFFFFF);
        let edge = |alpha: f32| match mode {
            ThemeMode::Dark => white.opacity(alpha),
            ThemeMode::Light => color(0x000000).opacity(alpha * 0.6),
        };
        let bridge_base = mix(bridge_word, web_app, 0.75);
        Self {
            mode,
            canvas,
            canvas_dot: crate::types::rgba(theme.canvas_dot).into(),
            text,
            text_quiet: color(theme.text_secondary),
            accent: color(theme.accent_primary),
            web_app,
            server,
            bridge_word,
            warning: color(theme.accent_warning),
            claim: color(theme.accent_claim),
            ground: faces_of(web_app, 0.135, mode),
            slab: faces_of(web_app, 0.181, mode),
            sends: faces_of(web_app, 0.505, mode),
            answers: faces_of(server, 0.505, mode),
            bridge: faces_of(bridge_base, 0.69, mode),
            tag_fill: canvas.opacity(0.94),
            tag_edge: edge(0.18),
            note_line: text.opacity(0.333),
            light: mix(bridge_word, white, 0.7),
            white,
            success: color(theme.accent_success),
            danger: color(theme.accent_danger),
            diff_added: color(theme.accent_success).opacity(if mode == ThemeMode::Dark {
                0.15
            } else {
                0.11
            }),
            diff_deleted: color(theme.accent_danger).opacity(if mode == ThemeMode::Dark {
                0.15
            } else {
                0.11
            }),
        }
    }

    pub fn part_color(&self, side: GroundSide) -> Hsla {
        match side {
            GroundSide::Sends => self.web_app,
            GroundSide::Answers => self.server,
        }
    }
}
