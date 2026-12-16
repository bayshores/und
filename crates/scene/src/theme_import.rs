//! Pure-Rust theme importers for Ghostty config files, Zed JSON themes, and
//! iTerm2 `.itermcolors` XML plists, with WCAG contrast safety clamping so
//! imported themes stay crisp and legible.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

use crate::theme::{ThemeId, ThemeMode, ThemeTokens};

/// Imports a Ghostty, Zed JSON, or iTerm2 `.itermcolors` file from disk.
pub fn import_theme_file(path: &Path) -> Result<ThemeTokens> {
    let bytes = std::fs::read(path).with_context(|| format!("couldn't read {}", path.display()))?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Imported theme");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    import_theme_bytes(stem, ext.as_deref(), &bytes)
}

/// Parses theme bytes by extension with safe content-based fallback.
pub fn import_theme_bytes(
    fallback_name: &str,
    extension: Option<&str>,
    bytes: &[u8],
) -> Result<ThemeTokens> {
    match extension {
        Some("itermcolors" | "plist" | "xml") => parse_itermcolors(fallback_name, bytes),
        Some("json") => {
            let text =
                std::str::from_utf8(bytes).context("this Zed theme isn't a UTF-8 text file")?;
            parse_zed_json(fallback_name, text)
        }
        _ => {
            let trimmed = bytes
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .map(|idx| &bytes[idx..])
                .unwrap_or(bytes);
            if trimmed.starts_with(b"<?xml") || trimmed.starts_with(b"<plist") {
                parse_itermcolors(fallback_name, bytes)
            } else if trimmed.starts_with(b"{") {
                let text =
                    std::str::from_utf8(bytes).context("this theme isn't a UTF-8 text file")?;
                parse_zed_json(fallback_name, text)
            } else {
                let text = std::str::from_utf8(bytes)
                    .context("this Ghostty theme isn't a UTF-8 text file")?;
                parse_ghostty(fallback_name, text)
            }
        }
    }
}

/// Parses a Ghostty theme file (`key = value` plus `palette = 0=#RRGGBB` entries).
pub fn parse_ghostty(name: &str, content: &str) -> Result<ThemeTokens> {
    let mut bg: Option<u32> = None;
    let mut fg: Option<u32> = None;
    let mut accent: Option<u32> = None;
    let mut selection_bg: Option<u32> = None;
    let mut palette: [Option<u32>; 16] = [None; 16];

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim().trim_matches('"');
        match key {
            "background" => bg = parse_hex_rgb(val),
            "foreground" => fg = parse_hex_rgb(val),
            "cursor-color" => accent = parse_hex_rgb(val),
            "selection-background" => selection_bg = parse_hex_rgb(val),
            "palette" => {
                if let Some((idx_str, hex_str)) = val.split_once('=') {
                    if let Ok(idx) = idx_str.trim().parse::<usize>() {
                        if idx < 16 {
                            palette[idx] = parse_hex_rgb(hex_str.trim());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let bg = bg.ok_or_else(|| anyhow!("this Ghostty theme has no background color"))?;
    let fg = fg.unwrap_or_else(|| default_fg_for_bg(bg));
    let raw = RawPalette {
        name: clean_theme_name(name),
        bg,
        fg,
        surface: None,
        code_bg: None,
        accent: accent.or(palette[4]).or(palette[1]),
        selection_bg,
        ansi: [
            palette[0], palette[1], palette[2], palette[3], palette[4], palette[5], palette[6],
            palette[7],
        ],
    };
    Ok(build_safe_theme(raw))
}

/// Parses a Zed JSON theme family (`themes[0].style`).
pub fn parse_zed_json(fallback_name: &str, content: &str) -> Result<ThemeTokens> {
    let root: Value = serde_json::from_str(content).context("this Zed theme isn't valid JSON")?;
    let theme_obj = root
        .get("themes")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| anyhow!("this Zed theme file has no themes in it"))?;

    let name = theme_obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_name);
    let style = theme_obj
        .get("style")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("this Zed theme has no style"))?;

    let get_color = |key: &str| -> Option<u32> {
        style
            .get(key)
            .and_then(Value::as_str)
            .and_then(parse_hex_rgb)
    };

    let bg = get_color("background")
        .or_else(|| get_color("editor.background"))
        .or_else(|| get_color("surface.background"))
        .ok_or_else(|| anyhow!("this Zed theme has no background color"))?;
    let fg = get_color("text").unwrap_or_else(|| default_fg_for_bg(bg));
    let surface =
        get_color("surface.background").or_else(|| get_color("elevated_surface.background"));
    let code_bg = get_color("editor.background");
    let selection_bg = get_color("element.selected").or_else(|| get_color("element.background"));

    let syntax = style.get("syntax").and_then(Value::as_object);
    let syn_color = |key: &str| -> Option<u32> {
        syntax
            .and_then(|map| map.get(key))
            .and_then(|v| v.get("color"))
            .and_then(Value::as_str)
            .and_then(parse_hex_rgb)
    };

    let ansi = [
        get_color("terminal.ansi.black"),
        get_color("terminal.ansi.red").or_else(|| get_color("error")),
        get_color("terminal.ansi.green").or_else(|| syn_color("string")),
        get_color("terminal.ansi.yellow").or_else(|| get_color("warning")),
        get_color("terminal.ansi.blue").or_else(|| syn_color("function")),
        get_color("terminal.ansi.magenta").or_else(|| syn_color("keyword")),
        get_color("terminal.ansi.cyan").or_else(|| syn_color("type")),
        get_color("terminal.ansi.white"),
    ];

    let accent = get_color("text.accent")
        .or_else(|| get_color("border.focused"))
        .or(ansi[4])
        .or(ansi[5]);

    let raw = RawPalette {
        name: clean_theme_name(name),
        bg,
        fg,
        surface,
        code_bg,
        accent,
        selection_bg,
        ansi,
    };
    Ok(build_safe_theme(raw))
}

/// Parses an iTerm2 `.itermcolors` XML property list via `plist::from_bytes`.
pub fn parse_itermcolors(name: &str, bytes: &[u8]) -> Result<ThemeTokens> {
    let dict: HashMap<String, plist::Value> =
        plist::from_bytes(bytes).context("this isn't a valid iTerm theme file")?;

    let read_color = |key: &str| -> Option<u32> {
        let entry = dict.get(key)?.as_dictionary()?;
        let r = plist_component(entry.get("Red Component")?)?;
        let g = plist_component(entry.get("Green Component")?)?;
        let b = plist_component(entry.get("Blue Component")?)?;
        Some(rgb_from_floats(r, g, b))
    };

    let Some(bg) = read_color("Background Color") else {
        bail!("this iTerm theme has no background color");
    };
    let fg = read_color("Foreground Color").unwrap_or_else(|| default_fg_for_bg(bg));
    let selection_bg = read_color("Selection Color");
    let cursor = read_color("Cursor Color");

    let ansi = [
        read_color("Ansi 0 Color"),
        read_color("Ansi 1 Color"),
        read_color("Ansi 2 Color"),
        read_color("Ansi 3 Color"),
        read_color("Ansi 4 Color"),
        read_color("Ansi 5 Color"),
        read_color("Ansi 6 Color"),
        read_color("Ansi 7 Color"),
    ];

    let raw = RawPalette {
        name: clean_theme_name(name),
        bg,
        fg,
        surface: None,
        code_bg: None,
        accent: cursor.or(ansi[4]).or(ansi[1]),
        selection_bg,
        ansi,
    };
    Ok(build_safe_theme(raw))
}

struct RawPalette {
    name: String,
    bg: u32,
    fg: u32,
    surface: Option<u32>,
    code_bg: Option<u32>,
    accent: Option<u32>,
    selection_bg: Option<u32>,
    ansi: [Option<u32>; 8],
}

fn build_safe_theme(raw: RawPalette) -> ThemeTokens {
    let is_light = relative_luminance(raw.bg) >= 0.42;
    let mode = if is_light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    let base = match mode {
        ThemeMode::Light => ThemeTokens::coastal_linen(),
        ThemeMode::Dark => ThemeTokens::static_noir(),
    };

    let canvas_bg = raw.bg;
    let surface_primary = raw.surface.unwrap_or_else(|| {
        if is_light {
            mix(canvas_bg, 0xFFFFFF, 0.55)
        } else {
            mix(canvas_bg, 0xFFFFFF, 0.04)
        }
    });
    let surface_sheet = if is_light {
        mix(canvas_bg, 0xFFFFFF, 0.42)
    } else {
        mix(canvas_bg, 0xFFFFFF, 0.05)
    };
    let surface_elevated = raw.selection_bg.unwrap_or_else(|| {
        if is_light {
            mix(canvas_bg, 0x000000, 0.05)
        } else {
            mix(canvas_bg, 0xFFFFFF, 0.08)
        }
    });
    let surface_tray = if is_light {
        mix(canvas_bg, 0x000000, 0.06)
    } else {
        mix(canvas_bg, 0x000000, 0.16)
    };
    let surface_code = raw.code_bg.unwrap_or_else(|| {
        if is_light {
            mix(canvas_bg, 0x000000, 0.03)
        } else {
            mix(canvas_bg, 0x000000, 0.18)
        }
    });
    let popover_bg = if is_light {
        mix(canvas_bg, 0xFFFFFF, 0.35)
    } else {
        mix(canvas_bg, 0xFFFFFF, 0.06)
    };

    // Enforce crisp WCAG contrast ratios so imported themes never render unreadable text.
    let text_primary = ensure_contrast(raw.fg, surface_primary, 7.0, is_light);
    let text_secondary = ensure_contrast(
        mix(text_primary, surface_primary, 0.24),
        surface_primary,
        4.5,
        is_light,
    );
    let text_muted = ensure_contrast(
        mix(text_primary, surface_primary, 0.42),
        surface_primary,
        3.2,
        is_light,
    );

    let accent_primary = ensure_contrast(
        raw.accent.unwrap_or(base.accent_primary),
        surface_primary,
        3.2,
        is_light,
    );
    let accent_danger = ensure_contrast(
        raw.ansi[1].unwrap_or(base.accent_danger),
        surface_primary,
        3.2,
        is_light,
    );
    let accent_success = ensure_contrast(
        raw.ansi[2].unwrap_or(base.accent_success),
        surface_primary,
        3.2,
        is_light,
    );
    let accent_incoming = ensure_contrast(
        raw.ansi[3].unwrap_or(base.accent_incoming),
        surface_primary,
        3.0,
        is_light,
    );
    let accent_outgoing = ensure_contrast(
        raw.ansi[4].unwrap_or(accent_primary),
        surface_primary,
        3.2,
        is_light,
    );
    let syntax_keyword = ensure_contrast(
        raw.ansi[5].unwrap_or(base.syntax_keyword),
        surface_code,
        3.5,
        is_light,
    );
    let syntax_type = ensure_contrast(
        raw.ansi[6].unwrap_or(base.syntax_type),
        surface_code,
        3.5,
        is_light,
    );

    let parts = derive_part_colors(
        canvas_bg,
        text_primary,
        is_light,
        PartSources {
            blue: raw.ansi[4],
            yellow: raw.ansi[3],
            cyan: raw.ansi[6],
            red: raw.ansi[1],
        },
    );

    let palette_dots = [
        raw.ansi[0].unwrap_or(base.palette_dots[0]),
        accent_danger,
        accent_success,
        accent_incoming,
        accent_outgoing,
        syntax_keyword,
        syntax_type,
        raw.ansi[7].unwrap_or(base.palette_dots[7]),
    ];

    let slug = slugify(&raw.name);
    let border_base = if is_light { 0x181C26 } else { 0xFFFFFF };

    ThemeTokens {
        id: ThemeId::Custom(slug),
        name: raw.name,
        mode,
        is_builtin: false,
        window_bg: with_alpha(canvas_bg, 0xEE),
        window_bg_opaque: canvas_bg,
        window_border: with_alpha(border_base, 0x24),
        canvas_bg,
        canvas_dot: with_alpha(border_base, 0x1A),
        surface_primary,
        surface_sheet,
        surface_elevated,
        surface_code,
        popover_bg,
        control_bg: with_alpha(surface_tray, 0xD8),
        control_active_bg: if is_light {
            with_alpha(surface_primary, 0xFF)
        } else {
            with_alpha(0xFFFFFF, 0x22)
        },
        control_hover_bg: if is_light {
            with_alpha(mix(canvas_bg, 0x000000, 0.09), 0xFF)
        } else {
            with_alpha(0xFFFFFF, 0x1C)
        },
        border_subtle: with_alpha(border_base, 0x1A),
        border_strong: with_alpha(border_base, 0x32),
        text_primary,
        text_secondary,
        text_muted,
        accent_primary,
        accent_incoming,
        accent_outgoing,
        accent_success,
        accent_danger,
        accent_web_app: parts.web_app,
        accent_server: parts.server,
        accent_bridge: parts.bridge,
        accent_warning: parts.warning,
        accent_claim: parts.claim,
        primary_cta_bg: text_primary,
        primary_cta_text: surface_primary,
        syntax_keyword,
        syntax_string: accent_success,
        syntax_function: accent_outgoing,
        syntax_type,
        syntax_comment: text_muted,
        syntax_code: text_primary,
        swatch_bg: canvas_bg,
        swatch_fg: text_primary,
        swatch_chip_bg: surface_elevated,
        swatch_bar_bg: accent_primary,
        palette_dots,
    }
}

/// The colors of a theme that the part colors are derived from. A color the
/// theme does not have is `None`, and the built-in theme of the same mode
/// stands in for it.
pub struct PartSources {
    pub blue: Option<u32>,
    pub yellow: Option<u32>,
    pub cyan: Option<u32>,
    pub red: Option<u32>,
}

/// The colors for a web app, a server, a bridge, a warning, and what an
/// agent claims is wrong.
pub struct PartColors {
    pub web_app: u32,
    pub server: u32,
    pub bridge: u32,
    pub warning: u32,
    pub claim: u32,
}

/// Two part colors closer than this (distance in RGB, out of about 441)
/// are too alike to tell apart in a picture.
pub const PART_COLOR_MIN_DISTANCE: f64 = 40.0;

/// How readable a part color must be on the canvas.
pub const PART_COLOR_MIN_CONTRAST: f64 = 4.5;

pub fn color_distance(a: u32, b: u32) -> f64 {
    let (ar, ag, ab) = unpack(a);
    let (br, bg, bb) = unpack(b);
    let squares = (ar - br).powi(2) + (ag - bg).powi(2) + (ab - bb).powi(2);
    squares.sqrt() * 255.0
}

/// Derives the web app, server, bridge and warning colors of a theme from
/// its blue, yellow and cyan. Each one is made readable on the canvas. When
/// a color is too close to one already chosen, the next try is the color of
/// the built-in theme of the same mode, then that color pulled toward the text.
pub fn derive_part_colors(
    canvas_bg: u32,
    text_primary: u32,
    is_light: bool,
    sources: PartSources,
) -> PartColors {
    let base = if is_light {
        ThemeTokens::coastal_linen()
    } else {
        ThemeTokens::static_noir()
    };
    let warm_anchor = if is_light { 0x6B5A44 } else { 0xE8DCC8 };

    // The web app is a calm, pale blue; the server a muted tan.
    let web_app = (
        sources
            .blue
            .map(|blue| mix(blue, text_primary, 0.3))
            .unwrap_or(base.accent_web_app),
        base.accent_web_app,
    );
    let bridge = (
        sources.cyan.unwrap_or(base.accent_bridge),
        base.accent_bridge,
    );
    let warning = (
        sources.yellow.unwrap_or(base.accent_warning),
        base.accent_warning,
    );
    // What an agent claims is wrong: the theme's red, softened toward the
    // text so it reads as a remark, not an alarm.
    let claim = (
        sources
            .red
            .map(|red| mix(red, text_primary, 0.15))
            .unwrap_or(base.accent_claim),
        base.accent_claim,
    );
    let server = (
        sources
            .yellow
            .map(|yellow| mix(yellow, warm_anchor, 0.45))
            .unwrap_or(base.accent_server),
        base.accent_server,
    );

    let mut chosen: Vec<u32> = Vec::with_capacity(4);
    let mut pick = |(derived, fallback): (u32, u32)| -> u32 {
        let mut candidates = vec![derived, fallback];
        for step in [0.2, 0.4, 0.6] {
            candidates.push(mix(fallback, text_primary, step));
        }
        let readable: Vec<u32> = candidates
            .into_iter()
            .map(|color| ensure_contrast(color, canvas_bg, PART_COLOR_MIN_CONTRAST, is_light))
            .collect();
        let gap = |color: u32| {
            chosen
                .iter()
                .map(|&other| color_distance(color, other))
                .fold(f64::INFINITY, f64::min)
        };
        let color = readable
            .iter()
            .copied()
            .find(|&color| gap(color) >= PART_COLOR_MIN_DISTANCE)
            .unwrap_or_else(|| {
                readable
                    .iter()
                    .copied()
                    .max_by(|&a, &b| gap(a).total_cmp(&gap(b)))
                    .unwrap_or(derived)
            });
        chosen.push(color);
        color
    };

    let web_app = pick(web_app);
    let bridge = pick(bridge);
    let warning = pick(warning);
    let server = pick(server);
    let claim = pick(claim);
    PartColors {
        web_app,
        server,
        bridge,
        warning,
        claim,
    }
}

fn plist_component(value: &plist::Value) -> Option<f64> {
    value
        .as_real()
        .or_else(|| value.as_signed_integer().map(|v| v as f64))
        .or_else(|| value.as_unsigned_integer().map(|v| v as f64))
}

fn rgb_from_floats(r: f64, g: f64, b: f64) -> u32 {
    let to_byte = |v: f64| -> u32 { (v.clamp(0.0, 1.0) * 255.0).round() as u32 };
    (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b)
}

/// Parses `#RGB`, `#RRGGBB`, `#RRGGBBAA`, or bare `RRGGBB` into `0xRRGGBB`.
pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    match hex.len() {
        3 => {
            let bytes = hex.as_bytes();
            let r = hex_nibble(bytes[0])?;
            let g = hex_nibble(bytes[1])?;
            let b = hex_nibble(bytes[2])?;
            Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
        }
        6 => u32::from_str_radix(hex, 16).ok(),
        8 => u32::from_str_radix(&hex[0..6], 16).ok(),
        _ => None,
    }
}

fn hex_nibble(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a' + 10) as u32),
        b'A'..=b'F' => Some((byte - b'A' + 10) as u32),
        _ => None,
    }
}

fn with_alpha(rgb: u32, alpha: u8) -> u32 {
    ((rgb & 0x00FF_FFFF) << 8) | (alpha as u32)
}

fn default_fg_for_bg(bg: u32) -> u32 {
    if relative_luminance(bg) >= 0.42 {
        0x14171F
    } else {
        0xF4F6FA
    }
}

fn unpack(rgb: u32) -> (f64, f64, f64) {
    let r = ((rgb >> 16) & 0xFF) as f64 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f64 / 255.0;
    let b = (rgb & 0xFF) as f64 / 255.0;
    (r, g, b)
}

fn mix(a: u32, b: u32, factor: f64) -> u32 {
    let t = factor.clamp(0.0, 1.0);
    let (ar, ag, ab) = unpack(a);
    let (br, bg, bb) = unpack(b);
    rgb_from_floats(ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t)
}

/// Computes WCAG 2.1 relative luminance in `[0.0, 1.0]`.
pub fn relative_luminance(rgb: u32) -> f64 {
    let linear = |c: f64| {
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = unpack(rgb);
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// Computes WCAG 2.1 contrast ratio in `[1.0, 21.0]`.
pub fn contrast_ratio(fg: u32, bg: u32) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (bright, dark) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (bright + 0.05) / (dark + 0.05)
}

/// Gently nudges `fg` toward deep ink (on light backgrounds) or crisp paper
/// (on dark backgrounds) until its WCAG contrast against `bg` meets `min_ratio`.
pub fn ensure_contrast(fg: u32, bg: u32, min_ratio: f64, is_light_bg: bool) -> u32 {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let anchor = if is_light_bg { 0x10131A } else { 0xF7F9FC };
    let mut best = fg;
    for step in 1..=20 {
        let candidate = mix(fg, anchor, step as f64 / 20.0);
        best = candidate;
        if contrast_ratio(candidate, bg) >= min_ratio {
            return candidate;
        }
    }
    best
}

fn clean_theme_name(raw: &str) -> String {
    let cleaned = raw.replace(['_', '-'], " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Imported theme".to_string()
    } else {
        trimmed.to_string()
    }
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let slug = out.trim_matches('-').to_string();
    if slug.is_empty() {
        "imported-theme".to_string()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GHOSTTY: &str = r#"
# Tokyo Night sample for Ghostty
background = 1a1b26
foreground = c0caf5
cursor-color = 7aa2f7
selection-background = 283457
palette = 0=#15161e
palette = 1=#f7768e
palette = 2=#9ece6a
palette = 3=#e0af68
palette = 4=#7aa2f7
palette = 5=#bb9af7
palette = 6=#7dcfff
palette = 7=#a9b1d6
"#;

    const SAMPLE_ZED_JSON: &str = r##"{
  "name": "Morning Paper",
  "themes": [
    {
      "name": "Morning Paper Light",
      "appearance": "light",
      "style": {
        "background": "#faf7f0ff",
        "surface.background": "#ffffff",
        "editor.background": "#f5f1e8",
        "text": "#1b1d24",
        "text.accent": "#2563eb",
        "terminal.ansi.red": "#c53030",
        "terminal.ansi.green": "#2f855a",
        "terminal.ansi.yellow": "#b7791f",
        "terminal.ansi.blue": "#2b6cb0",
        "terminal.ansi.magenta": "#6b46c1",
        "terminal.ansi.cyan": "#2c7a7b"
      }
    }
  ]
}"##;

    const SAMPLE_ITERM_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Background Color</key>
  <dict>
    <key>Red Component</key><real>0.09</real>
    <key>Green Component</key><real>0.10</real>
    <key>Blue Component</key><real>0.14</real>
  </dict>
  <key>Foreground Color</key>
  <dict>
    <key>Red Component</key><real>0.92</real>
    <key>Green Component</key><real>0.94</real>
    <key>Blue Component</key><real>0.97</real>
  </dict>
  <key>Ansi 1 Color</key>
  <dict>
    <key>Red Component</key><real>0.88</real>
    <key>Green Component</key><real>0.33</real>
    <key>Blue Component</key><real>0.33</real>
  </dict>
  <key>Ansi 4 Color</key>
  <dict>
    <key>Red Component</key><real>0.42</real>
    <key>Green Component</key><real>0.66</real>
    <key>Blue Component</key><real>0.92</real>
  </dict>
</dict>
</plist>
"#;

    #[test]
    fn parses_ghostty_theme_and_palette() {
        let theme = parse_ghostty("tokyo-night", SAMPLE_GHOSTTY).expect("parse ghostty");
        assert_eq!(theme.mode, ThemeMode::Dark);
        assert_eq!(theme.canvas_bg, 0x1A1B26);
        assert_eq!(theme.id, ThemeId::Custom("tokyo-night".to_string()));
        assert!(!theme.is_builtin);
        assert!(contrast_ratio(theme.text_primary, theme.surface_primary) >= 7.0);
    }

    #[test]
    fn parses_zed_json_light_theme() {
        let theme = parse_zed_json("fallback", SAMPLE_ZED_JSON).expect("parse zed");
        assert_eq!(theme.mode, ThemeMode::Light);
        assert_eq!(theme.name, "Morning Paper Light");
        assert_eq!(theme.canvas_bg, 0xFAF7F0);
        assert_eq!(theme.surface_primary, 0xFFFFFF);
        assert!(contrast_ratio(theme.text_primary, theme.surface_primary) >= 7.0);
    }

    #[test]
    fn parses_itermcolors_xml_theme() {
        let theme =
            parse_itermcolors("Midnight", SAMPLE_ITERM_XML.as_bytes()).expect("parse iterm");
        assert_eq!(theme.mode, ThemeMode::Dark);
        assert_eq!(theme.name, "Midnight");
        assert!(contrast_ratio(theme.text_primary, theme.surface_primary) >= 7.0);
    }

    #[test]
    fn clamps_low_contrast_grey_on_grey_imports() {
        let bad_ghostty = "background = #222222\nforeground = #333333\npalette = 4=#2a2a30\n";
        let theme = parse_ghostty("muddy", bad_ghostty).expect("parse muddy");
        assert!(
            contrast_ratio(theme.text_primary, theme.surface_primary) >= 7.0,
            "primary text contrast should be clamped >= 7.0"
        );
        assert!(
            contrast_ratio(theme.accent_outgoing, theme.surface_primary) >= 3.2,
            "accent contrast should be clamped >= 3.2"
        );
    }

    #[test]
    fn auto_detects_format_without_extension() {
        let zed = import_theme_bytes("zed-auto", None, SAMPLE_ZED_JSON.as_bytes())
            .expect("auto detect zed");
        assert_eq!(zed.mode, ThemeMode::Light);

        let iterm = import_theme_bytes("iterm-auto", None, SAMPLE_ITERM_XML.as_bytes())
            .expect("auto detect iterm");
        assert_eq!(iterm.mode, ThemeMode::Dark);

        let ghostty = import_theme_bytes("ghostty-auto", None, SAMPLE_GHOSTTY.as_bytes())
            .expect("auto detect ghostty");
        assert_eq!(ghostty.mode, ThemeMode::Dark);
    }

    fn assert_distinct_readable_part_colors(theme: &ThemeTokens) {
        let parts = [
            theme.accent_web_app,
            theme.accent_server,
            theme.accent_bridge,
            theme.accent_warning,
            theme.accent_claim,
        ];
        for (i, a) in parts.iter().enumerate() {
            assert!(
                contrast_ratio(*a, theme.canvas_bg) >= PART_COLOR_MIN_CONTRAST,
                "{}: {a:06X} is hard to read on the canvas",
                theme.name
            );
            for b in &parts[..i] {
                assert!(
                    color_distance(*a, *b) >= PART_COLOR_MIN_DISTANCE,
                    "{}: {a:06X} is too close to {b:06X}",
                    theme.name
                );
            }
        }
    }

    #[test]
    fn imported_themes_of_every_format_get_four_distinct_readable_part_colors() {
        let ghostty = parse_ghostty("tokyo-night", SAMPLE_GHOSTTY).expect("parse ghostty");
        let zed = parse_zed_json("fallback", SAMPLE_ZED_JSON).expect("parse zed");
        let iterm =
            parse_itermcolors("Midnight", SAMPLE_ITERM_XML.as_bytes()).expect("parse iterm");
        for theme in [&ghostty, &zed, &iterm] {
            assert_distinct_readable_part_colors(theme);
        }
    }

    #[test]
    fn imported_themes_with_a_dull_palette_still_get_distinct_part_colors() {
        // Every color is the same grey, dark and light.
        let dark = "background = #222222\nforeground = #dddddd\n\
            palette = 3=#888888\npalette = 4=#888888\npalette = 6=#888888\n";
        let light = "background = #f0f0f0\nforeground = #222222\n\
            palette = 3=#888888\npalette = 4=#888888\npalette = 6=#888888\n";
        for source in [dark, light] {
            let theme = parse_ghostty("dull", source).expect("parse dull");
            assert_distinct_readable_part_colors(&theme);
        }
        // A palette with no colors at all uses the built-in ones.
        let bare = parse_ghostty("bare", "background = #101010\n").expect("parse bare");
        assert_distinct_readable_part_colors(&bare);
    }
}
