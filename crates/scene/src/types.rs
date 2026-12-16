//! Window-independent geometry, color, and typography primitives shared by
//! the 3D scene engine (Desktop GPUI and Web HTML5 Canvas).

use serde::{Deserialize, Serialize};

/// A 2D point in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point<T = f32> {
    pub x: T,
    pub y: T,
}

impl<T> Point<T> {
    #[inline]
    pub const fn new(x: T, y: T) -> Self {
        Self { x, y }
    }
}

#[inline]
pub const fn point<T>(x: T, y: T) -> Point<T> {
    Point { x, y }
}

/// A 2D size in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size<T = f32> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    #[inline]
    pub const fn new(width: T, height: T) -> Self {
        Self { width, height }
    }
}

#[inline]
pub const fn size<T>(width: T, height: T) -> Size<T> {
    Size { width, height }
}

/// An axis-aligned rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bounds<T = f32> {
    pub origin: Point<T>,
    pub size: Size<T>,
}

impl Bounds<f32> {
    #[inline]
    pub const fn new(origin: Point<f32>, size: Size<f32>) -> Self {
        Self { origin, size }
    }

    #[inline]
    pub fn from_corners(top_left: Point<f32>, bottom_right: Point<f32>) -> Self {
        Self {
            origin: top_left,
            size: Size {
                width: bottom_right.x - top_left.x,
                height: bottom_right.y - top_left.y,
            },
        }
    }

    #[inline]
    pub fn left(&self) -> f32 {
        self.origin.x
    }

    #[inline]
    pub fn right(&self) -> f32 {
        self.origin.x + self.size.width
    }

    #[inline]
    pub fn top(&self) -> f32 {
        self.origin.y
    }

    #[inline]
    pub fn bottom(&self) -> f32 {
        self.origin.y + self.size.height
    }

    #[inline]
    pub fn center(&self) -> Point<f32> {
        Point {
            x: self.origin.x + self.size.width * 0.5,
            y: self.origin.y + self.size.height * 0.5,
        }
    }

    #[inline]
    pub fn contains(&self, p: &Point<f32>) -> bool {
        p.x >= self.left() && p.x <= self.right() && p.y >= self.top() && p.y <= self.bottom()
    }

    #[inline]
    pub fn intersects(&self, other: &Self) -> bool {
        self.left() < other.right()
            && self.right() > other.left()
            && self.top() < other.bottom()
            && self.bottom() > other.top()
    }

    #[inline]
    pub fn union(&self, other: &Self) -> Self {
        let min_x = self.left().min(other.left());
        let min_y = self.top().min(other.top());
        let max_x = self.right().max(other.right());
        let max_y = self.bottom().max(other.bottom());
        Self::from_corners(point(min_x, min_y), point(max_x, max_y))
    }
}

/// Linear RGBA color with channels in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    #[inline]
    pub fn to_css_rgba(self) -> String {
        format!(
            "rgba({},{},{},{:.4})",
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            self.a.clamp(0.0, 1.0)
        )
    }
}

/// Constructs an opaque `Rgba` from `0xRRGGBB`.
#[inline]
pub fn rgb(hex: u32) -> Rgba {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;
    Rgba { r, g, b, a: 1.0 }
}

/// Constructs a translucent `Rgba` from `0xRRGGBBAA`.
#[inline]
pub fn rgba(hex: u32) -> Rgba {
    let r = ((hex >> 24) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let b = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let a = (hex & 0xFF) as f32 / 255.0;
    Rgba { r, g, b, a }
}

/// HSLA color with all channels in `0.0..=1.0` (matching GPUI's `Hsla`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hsla {
    pub h: f32,
    pub s: f32,
    pub l: f32,
    pub a: f32,
}

#[inline]
pub const fn hsla(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla { h, s, l, a }
}

impl Hsla {
    #[inline]
    pub fn opacity(mut self, factor: f32) -> Self {
        self.a *= factor;
        self
    }

    #[inline]
    pub fn alpha(mut self, a: f32) -> Self {
        self.a = a;
        self
    }

    /// Alpha-blends `other` on top of `self` (matching GPUI's `Hsla::blend`).
    pub fn blend(self, other: Self) -> Self {
        let alpha = other.a;
        let inv = 1.0 - alpha;
        let a = Rgba::from(self);
        let b = Rgba::from(other);
        let out_a = alpha + a.a * inv;
        if out_a <= 0.0 {
            return Hsla::default();
        }
        Rgba {
            r: (b.r * alpha + a.r * a.a * inv) / out_a,
            g: (b.g * alpha + a.g * a.a * inv) / out_a,
            b: (b.b * alpha + a.b * a.a * inv) / out_a,
            a: out_a,
        }
        .into()
    }

    /// Formats as CSS `rgba(r,g,b,a)` for exact HTML5 Canvas color parity.
    #[inline]
    pub fn to_css_rgba(self) -> String {
        Rgba::from(self).to_css_rgba()
    }
}

impl From<Rgba> for Hsla {
    fn from(color: Rgba) -> Self {
        let r = color.r;
        let g = color.g;
        let b = color.b;
        let max = r.max(g.max(b));
        let min = r.min(g.min(b));
        let delta = max - min;
        let l = (max + min) / 2.0;
        let s = if l == 0.0 || l == 1.0 {
            0.0
        } else {
            (max - l) / l.min(1.0 - l)
        };
        let h = if delta == 0.0 {
            0.0
        } else if max == r {
            let mut seg = (g - b) / delta;
            if seg < 0.0 {
                seg += 6.0;
            }
            seg / 6.0
        } else if max == g {
            ((b - r) / delta + 2.0) / 6.0
        } else {
            ((r - g) / delta + 4.0) / 6.0
        };
        Self {
            h: h.rem_euclid(1.0),
            s: s.clamp(0.0, 1.0),
            l: l.clamp(0.0, 1.0),
            a: color.a,
        }
    }
}

impl From<Hsla> for Rgba {
    fn from(color: Hsla) -> Self {
        let h = color.h;
        let s = color.s;
        let l = color.l;
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
        let m = l - c / 2.0;
        let (r, g, b) = if h < 1.0 / 6.0 {
            (c, x, 0.0)
        } else if h < 2.0 / 6.0 {
            (x, c, 0.0)
        } else if h < 3.0 / 6.0 {
            (0.0, c, x)
        } else if h < 4.0 / 6.0 {
            (0.0, x, c)
        } else if h < 5.0 / 6.0 {
            (x, 0.0, c)
        } else {
            (c, 0.0, x)
        };
        Self {
            r: (r + m).clamp(0.0, 1.0),
            g: (g + m).clamp(0.0, 1.0),
            b: (b + m).clamp(0.0, 1.0),
            a: color.a,
        }
    }
}

/// Font weight matching CSS / GPUI numeric weights (`400.0` normal, `700.0` bold).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontWeight(pub f32);

impl FontWeight {
    pub const THIN: Self = Self(100.0);
    pub const EXTRA_LIGHT: Self = Self(200.0);
    pub const LIGHT: Self = Self(300.0);
    pub const NORMAL: Self = Self(400.0);
    pub const MEDIUM: Self = Self(500.0);
    pub const SEMIBOLD: Self = Self(600.0);
    pub const BOLD: Self = Self(700.0);
    pub const EXTRA_BOLD: Self = Self(800.0);
    pub const BLACK: Self = Self(900.0);
}

impl Default for FontWeight {
    fn default() -> Self {
        Self::NORMAL
    }
}
