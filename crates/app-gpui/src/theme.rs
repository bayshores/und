//! Theme tokens for all 6 built-in themes (3 Light, 3 Dark), OS appearance
//! synchronization, and settings persistence in `dirs::config_dir()/und/settings.json`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use gpui::{rgb, rgba, Global, Rgba, WindowAppearance};
use serde::{Deserialize, Serialize};
use und_core::agents;

/// Light or Dark polarity of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub fn from_window_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
        }
    }
}

/// Stable identifier for built-in and imported themes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeId {
    AlpineMilk,
    ButtercreamDiner,
    CoastalLinen,
    SonoranDusk,
    StaticNoir,
    VelvetDusk,
    Custom(String),
}

impl ThemeId {
    pub fn builtin_light() -> [Self; 3] {
        [Self::AlpineMilk, Self::ButtercreamDiner, Self::CoastalLinen]
    }

    pub fn builtin_dark() -> [Self; 3] {
        [Self::SonoranDusk, Self::StaticNoir, Self::VelvetDusk]
    }
}

/// User preference for opening files in an external code editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorPreference {
    #[default]
    Auto,
    Cursor,
    Zed,
    VsCode,
    SystemDefault,
}

impl EditorPreference {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Cursor,
        Self::Zed,
        Self::VsCode,
        Self::SystemDefault,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "First editor found",
            Self::Cursor => "Cursor",
            Self::Zed => "Zed",
            Self::VsCode => "VS Code",
            Self::SystemDefault => "Default app",
        }
    }
}

/// Whether an agent has explained a recent project (complete or stopped early).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplainProgress {
    #[default]
    None,
    Saved,
    Paused,
}

/// A recently opened project remembered on the Welcome screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProject {
    pub path: PathBuf,
    pub name: String,
    pub summary: String,
    pub file_count: usize,
    pub code_file_count: usize,
    /// When the project was last opened, in seconds since 1970 (UTC).
    /// Lists saved before this field existed have no time.
    #[serde(default)]
    pub opened_at: Option<u64>,
    /// Whether this project has saved features (`Saved`), stopped early with
    /// features left to read (`Paused`), or neither (`None`).
    #[serde(default, deserialize_with = "lenient")]
    pub explain_progress: ExplainProgress,
}

/// Complete visual token set for a single theme.
///
/// Colors are stored as `0xRRGGBB` (`u32`) for opaque colors and `0xRRGGBBAA` (`u32`)
/// for translucent surfaces and hairline borders so tokens serialize cleanly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeTokens {
    pub id: ThemeId,
    pub name: String,
    pub mode: ThemeMode,
    pub is_builtin: bool,

    // Window and drafting canvas
    pub window_bg: u32,
    pub window_bg_opaque: u32,
    pub window_border: u32,
    pub canvas_bg: u32,
    pub canvas_dot: u32,

    // Elevated surfaces
    pub surface_primary: u32,
    pub surface_sheet: u32,
    pub surface_elevated: u32,
    pub surface_code: u32,
    pub popover_bg: u32,

    // Interactive controls
    pub control_bg: u32,
    pub control_active_bg: u32,
    pub control_hover_bg: u32,
    pub border_subtle: u32,
    pub border_strong: u32,

    // Typography
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,

    // Semantic and fiber accents
    pub accent_primary: u32,
    pub accent_incoming: u32,
    pub accent_outgoing: u32,
    pub accent_success: u32,
    pub accent_danger: u32,
    /// Words and things that belong to a web app part of a project.
    /// `0` in a theme saved by an older version: see `fill_missing_part_colors`.
    #[serde(default)]
    pub accent_web_app: u32,
    /// Words and things that belong to a server part of a project.
    #[serde(default)]
    pub accent_server: u32,
    /// Words and things that belong to a bridge, a request that goes
    /// from one part to another.
    #[serde(default)]
    pub accent_bridge: u32,
    /// Words and things that warn about a part, such as a missing check.
    #[serde(default)]
    pub accent_warning: u32,
    /// What an agent claims is wrong in the code, such as a bug: red, apart
    /// from the warning color of facts read from the code.
    #[serde(default)]
    pub accent_claim: u32,
    pub primary_cta_bg: u32,
    pub primary_cta_text: u32,

    // Code syntax highlighting
    pub syntax_keyword: u32,
    pub syntax_string: u32,
    pub syntax_function: u32,
    pub syntax_type: u32,
    pub syntax_comment: u32,
    pub syntax_code: u32,

    // Rex-style theme swatch card preview metadata
    pub swatch_bg: u32,
    pub swatch_fg: u32,
    pub swatch_chip_bg: u32,
    pub swatch_bar_bg: u32,
    pub palette_dots: [u32; 8],
}

impl ThemeTokens {
    pub fn builtin(id: &ThemeId) -> Option<Self> {
        match id {
            ThemeId::AlpineMilk => Some(Self::alpine_milk()),
            ThemeId::ButtercreamDiner => Some(Self::buttercream_diner()),
            ThemeId::CoastalLinen => Some(Self::coastal_linen()),
            ThemeId::SonoranDusk => Some(Self::sonoran_dusk()),
            ThemeId::StaticNoir => Some(Self::static_noir()),
            ThemeId::VelvetDusk => Some(Self::velvet_dusk()),
            ThemeId::Custom(_) => None,
        }
    }

    pub fn alpine_milk() -> Self {
        Self {
            id: ThemeId::AlpineMilk,
            name: "Alpine Milk".to_string(),
            mode: ThemeMode::Light,
            is_builtin: true,
            window_bg: 0xF7F8FAEE,
            window_bg_opaque: 0xF7F8FA,
            window_border: 0x181C261F,
            canvas_bg: 0xF2F4F8,
            canvas_dot: 0x181C261A,
            surface_primary: 0xFFFFFF,
            surface_sheet: 0xFAFBFD,
            surface_elevated: 0xEEF2F7,
            surface_code: 0xF4F6FA,
            popover_bg: 0xFAFBFD,
            control_bg: 0xE7ECF4D8,
            control_active_bg: 0xFFFF_FFFF,
            control_hover_bg: 0xE2E8_F2FF,
            border_subtle: 0x181C2618,
            border_strong: 0x181C262E,
            text_primary: 0x181B22,
            text_secondary: 0x434C5C,
            text_muted: 0x5E6778,
            accent_primary: 0x3B82F6,
            accent_incoming: 0xD69E2E,
            accent_outgoing: 0x3B82F6,
            accent_success: 0x2F855A,
            accent_danger: 0xDC443B,
            accent_web_app: 0x56668F,
            accent_server: 0x86663C,
            accent_bridge: 0x0B6F87,
            accent_warning: 0x9A5F06,
            accent_claim: 0xB4432F,
            primary_cta_bg: 0x181B22,
            primary_cta_text: 0xFFFFFF,
            syntax_keyword: 0x805AD5,
            syntax_string: 0x2F855A,
            syntax_function: 0x3B82F6,
            syntax_type: 0x319795,
            syntax_comment: 0x5E6778,
            syntax_code: 0x181B22,
            swatch_bg: 0xF7F8FA,
            swatch_fg: 0x181B22,
            swatch_chip_bg: 0xDCE6F8,
            swatch_bar_bg: 0x3B82F6,
            palette_dots: [
                0x262930, 0xDC443B, 0x2F855A, 0xD69E2E, 0x3B82F6, 0x805AD5, 0x319795, 0xCBD5E1,
            ],
        }
    }

    pub fn buttercream_diner() -> Self {
        Self {
            id: ThemeId::ButtercreamDiner,
            name: "Buttercream Diner".to_string(),
            mode: ThemeMode::Light,
            is_builtin: true,
            window_bg: 0xF8F1DCEE,
            window_bg_opaque: 0xF8F1DC,
            window_border: 0x2A211622,
            canvas_bg: 0xF4EBD2,
            canvas_dot: 0x2A21161C,
            surface_primary: 0xFFFBF0,
            surface_sheet: 0xFAF3DF,
            surface_elevated: 0xEFE4C6,
            surface_code: 0xF4EBD3,
            popover_bg: 0xFAF4E2,
            control_bg: 0xE9DCBAD8,
            control_active_bg: 0xFFFB_F0FF,
            control_hover_bg: 0xE5D6_B0FF,
            border_subtle: 0x2A21161A,
            border_strong: 0x2A211630,
            text_primary: 0x2A2116,
            text_secondary: 0x534433,
            text_muted: 0x73614D,
            accent_primary: 0xC8623B,
            accent_incoming: 0xC48B1F,
            accent_outgoing: 0x4A6FA5,
            accent_success: 0x4A7C59,
            accent_danger: 0xC8623B,
            accent_web_app: 0x56668F,
            accent_server: 0x7A5F3C,
            accent_bridge: 0x0B6F87,
            accent_warning: 0x8F5C00,
            accent_claim: 0xA8322A,
            primary_cta_bg: 0x2A2116,
            primary_cta_text: 0xFFFBF0,
            syntax_keyword: 0x8B5E83,
            syntax_string: 0x4A7C59,
            syntax_function: 0x4A6FA5,
            syntax_type: 0x3D8B8B,
            syntax_comment: 0x73614D,
            syntax_code: 0x2A2116,
            swatch_bg: 0xF8F1DC,
            swatch_fg: 0x2A2116,
            swatch_chip_bg: 0xEDE0B8,
            swatch_bar_bg: 0xC8623B,
            palette_dots: [
                0x382D22, 0xC8623B, 0x4A7C59, 0xC48B1F, 0x4A6FA5, 0x8B5E83, 0x3D8B8B, 0xE2D5B5,
            ],
        }
    }

    pub fn coastal_linen() -> Self {
        Self {
            id: ThemeId::CoastalLinen,
            name: "Coastal Linen".to_string(),
            mode: ThemeMode::Light,
            is_builtin: true,
            window_bg: 0xF5F2ECEE,
            window_bg_opaque: 0xF5F2EC,
            window_border: 0x181C2620,
            canvas_bg: 0xF4F1EA,
            canvas_dot: 0x181C261D,
            surface_primary: 0xFFFFFF,
            surface_sheet: 0xFCFBF8,
            surface_elevated: 0xF4F1EA,
            surface_code: 0xF5F3EC,
            popover_bg: 0xFAF8F4,
            control_bg: 0xE9E5DDD4,
            control_active_bg: 0xFFFF_FFFF,
            control_hover_bg: 0xE2DE_D4FF,
            border_subtle: 0x181C2618,
            border_strong: 0x14171F30,
            text_primary: 0x14171F,
            text_secondary: 0x454E5E,
            text_muted: 0x5E6778,
            accent_primary: 0x2563EB,
            accent_incoming: 0xC27803,
            accent_outgoing: 0x2563EB,
            accent_success: 0x15803D,
            accent_danger: 0xDC2626,
            accent_web_app: 0x56668F,
            accent_server: 0x86663C,
            accent_bridge: 0x0B6F87,
            accent_warning: 0x9A5F06,
            accent_claim: 0xB4432F,
            primary_cta_bg: 0x14171F,
            primary_cta_text: 0xFFFFFF,
            syntax_keyword: 0x7C3AED,
            syntax_string: 0x15803D,
            syntax_function: 0x2563EB,
            syntax_type: 0x0F766E,
            syntax_comment: 0x4E596C,
            syntax_code: 0x181C26,
            swatch_bg: 0xF3F0E9,
            swatch_fg: 0x151822,
            swatch_chip_bg: 0xDCE6F2,
            swatch_bar_bg: 0x2563EB,
            palette_dots: [
                0x232833, 0x2563EB, 0x15803D, 0xC27803, 0x7C3AED, 0x0284C7, 0x0F766E, 0xDDD8CC,
            ],
        }
    }

    pub fn sonoran_dusk() -> Self {
        Self {
            id: ThemeId::SonoranDusk,
            name: "Sonoran Dusk".to_string(),
            mode: ThemeMode::Dark,
            is_builtin: true,
            window_bg: 0x181512EE,
            window_bg_opaque: 0x181512,
            window_border: 0xF4EFE824,
            canvas_bg: 0x13100E,
            canvas_dot: 0xF4EFE816,
            surface_primary: 0x1D1916,
            surface_sheet: 0x1F1B17,
            surface_elevated: 0x29231E,
            surface_code: 0x14110E,
            popover_bg: 0x211D19,
            control_bg: 0x171411CC,
            control_active_bg: 0xF4EFE822,
            control_hover_bg: 0xF4EFE814,
            border_subtle: 0xF4EFE81A,
            border_strong: 0xF4EFE82E,
            text_primary: 0xF4EFE8,
            text_secondary: 0xCFC8BE,
            text_muted: 0x9C9388,
            accent_primary: 0xD99B52,
            accent_incoming: 0xE0C070,
            accent_outgoing: 0x6B9BD2,
            accent_success: 0x7AB08C,
            accent_danger: 0xE06C5A,
            accent_web_app: 0xA6B4DC,
            accent_server: 0xD9BA92,
            accent_bridge: 0x7DCFE8,
            accent_warning: 0xE8CC4E,
            accent_claim: 0xE2705C,
            primary_cta_bg: 0xF4EFE8,
            primary_cta_text: 0x181512,
            syntax_keyword: 0xC48DB8,
            syntax_string: 0x7AB08C,
            syntax_function: 0x6B9BD2,
            syntax_type: 0x6EB0B0,
            syntax_comment: 0x9C9388,
            syntax_code: 0xEFEAE2,
            swatch_bg: 0x1A1714,
            swatch_fg: 0xF4EFE8,
            swatch_chip_bg: 0x2B251F,
            swatch_bar_bg: 0xD99B52,
            palette_dots: [
                0x2A2520, 0xD99B52, 0x7AB08C, 0xE0C070, 0x6B9BD2, 0xC48DB8, 0x6EB0B0, 0xCFC8BE,
            ],
        }
    }

    pub fn static_noir() -> Self {
        Self {
            id: ThemeId::StaticNoir,
            name: "Static Noir".to_string(),
            mode: ThemeMode::Dark,
            is_builtin: true,
            window_bg: 0x13131AEE,
            window_bg_opaque: 0x0E1016,
            window_border: 0xFFFFFF24,
            canvas_bg: 0x0B0B10,
            canvas_dot: 0xFFFFFF18,
            surface_primary: 0x13131A,
            surface_sheet: 0x14141C,
            surface_elevated: 0x1A1B24,
            surface_code: 0x0C0C12,
            popover_bg: 0x15161F,
            control_bg: 0x0E0E14CC,
            control_active_bg: 0xFFFF_FF22,
            control_hover_bg: 0xFFFF_FF1C,
            border_subtle: 0xFFFFFF1C,
            border_strong: 0xFFFFFF36,
            text_primary: 0xF4F6FA,
            text_secondary: 0xC0C8D6,
            text_muted: 0x929BAD,
            accent_primary: 0x6BA8EB,
            accent_incoming: 0xE5B567,
            accent_outgoing: 0x6BA8EB,
            accent_success: 0x8FD19E,
            accent_danger: 0xE0443E,
            accent_web_app: 0xA6B4DC,
            accent_server: 0xD9BA92,
            accent_bridge: 0x7DCFE8,
            accent_warning: 0xD9A04A,
            accent_claim: 0xE2705C,
            primary_cta_bg: 0xF2F4F8,
            primary_cta_text: 0x0C0D12,
            syntax_keyword: 0xCC9BF0,
            syntax_string: 0x98DAA6,
            syntax_function: 0x86BCFA,
            syntax_type: 0x67C8D8,
            syntax_comment: 0x9AA6BA,
            syntax_code: 0xEAEFF7,
            swatch_bg: 0x0D0D12,
            swatch_fg: 0xF5F7FA,
            swatch_chip_bg: 0x1C1D26,
            swatch_bar_bg: 0xE0443E,
            palette_dots: [
                0x1B1C24, 0xE0443E, 0x8FD19E, 0xE5B567, 0x6BA8EB, 0xC792EA, 0x67C8D8, 0xDCE1EB,
            ],
        }
    }

    pub fn velvet_dusk() -> Self {
        Self {
            id: ThemeId::VelvetDusk,
            name: "Velvet Dusk".to_string(),
            mode: ThemeMode::Dark,
            is_builtin: true,
            window_bg: 0x161322EE,
            window_bg_opaque: 0x161322,
            window_border: 0xD8D2EC24,
            canvas_bg: 0x110E1B,
            canvas_dot: 0xD8D2EC18,
            surface_primary: 0x1A1629,
            surface_sheet: 0x1D182D,
            surface_elevated: 0x262038,
            surface_code: 0x120F1D,
            popover_bg: 0x1F1A30,
            control_bg: 0x141020CC,
            control_active_bg: 0xD8D2EC24,
            control_hover_bg: 0xD8D2EC16,
            border_subtle: 0xD8D2EC1C,
            border_strong: 0xD8D2EC34,
            text_primary: 0xF2EEFA,
            text_secondary: 0xCFC7E5,
            text_muted: 0x9A91B5,
            accent_primary: 0xA78BFA,
            accent_incoming: 0xF0C674,
            accent_outgoing: 0x7AA2F7,
            accent_success: 0x7DD3A8,
            accent_danger: 0xF472B6,
            accent_web_app: 0xA6B4DC,
            accent_server: 0xD9BA92,
            accent_bridge: 0x7DCFE8,
            accent_warning: 0xD9A04A,
            accent_claim: 0xE2705C,
            primary_cta_bg: 0xF2EEFA,
            primary_cta_text: 0x161322,
            syntax_keyword: 0xA78BFA,
            syntax_string: 0x7DD3A8,
            syntax_function: 0x7AA2F7,
            syntax_type: 0x7DCFFF,
            syntax_comment: 0x9A91B5,
            syntax_code: 0xEDE8F7,
            swatch_bg: 0x161322,
            swatch_fg: 0xF2EEFA,
            swatch_chip_bg: 0x262038,
            swatch_bar_bg: 0xA78BFA,
            palette_dots: [
                0x221D33, 0xF472B6, 0x7DD3A8, 0xF0C674, 0x7AA2F7, 0xA78BFA, 0x7DCFFF, 0xD8D2EC,
            ],
        }
    }

    /// Gives a theme saved before the part colors existed (all `0`) four
    /// colors derived from its own colors, the same way an import gets them.
    pub fn fill_missing_part_colors(&mut self) {
        let parts = [
            self.accent_web_app,
            self.accent_server,
            self.accent_bridge,
            self.accent_warning,
            self.accent_claim,
        ];
        if parts.iter().all(|&color| color != 0) {
            return;
        }
        let derived = crate::theme_import::derive_part_colors(
            self.canvas_bg,
            self.text_primary,
            self.mode == ThemeMode::Light,
            crate::theme_import::PartSources {
                blue: Some(self.accent_outgoing),
                yellow: Some(self.accent_incoming),
                cyan: Some(self.syntax_type),
                red: Some(self.accent_danger),
            },
        );
        self.accent_web_app = derived.web_app;
        self.accent_server = derived.server;
        self.accent_bridge = derived.bridge;
        self.accent_warning = derived.warning;
        self.accent_claim = derived.claim;
    }

    pub fn active_ring_color(&self) -> Rgba {
        match self.mode {
            ThemeMode::Light => rgb(0x2563EB),
            ThemeMode::Dark => rgb(0x6BA8EB),
        }
    }

    pub fn window_surface(&self, use_glass: bool) -> Rgba {
        if use_glass {
            rgba(self.window_bg)
        } else {
            rgb(self.window_bg_opaque)
        }
    }
}

/// Persisted user settings stored at `dirs::config_dir()/und/settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub light_theme: ThemeId,
    pub dark_theme: ThemeId,
    /// When `None`, the app follows the OS Light or Dark appearance live.
    /// When `Some(mode)`, the user explicitly picked a theme of that polarity.
    #[serde(default)]
    pub mode_override: Option<ThemeMode>,
    #[serde(default)]
    pub editor: EditorPreference,
    #[serde(default)]
    pub recent_projects: Vec<RecentProject>,
    #[serde(default, deserialize_with = "deserialize_imported_themes")]
    pub imported_themes: Vec<ThemeTokens>,
    /// The "Less motion" switch: views change at once and nothing moves
    /// by itself, also when the computer's own setting is off.
    #[serde(default)]
    pub less_motion: bool,
    /// Which coding agent explains the projects, or none.
    #[serde(default, deserialize_with = "lenient")]
    pub agent: AgentChoice,
    /// When und may spend that agent's tokens.
    #[serde(default, deserialize_with = "lenient")]
    pub spend: SpendRule,
    /// The id of the agent used last (`"command"` for another command).
    #[serde(default, deserialize_with = "lenient")]
    pub last_agent: Option<String>,
    /// The yeses to "explain this project with this agent?", kept here
    /// and never in the project, so a `.und` folder that came with a
    /// cloned project cannot say the person agreed.
    #[serde(default, deserialize_with = "lenient")]
    pub explain_allowed: Vec<ExplainAllowed>,
    /// The app's sounds: on unless the person turned them off. Apart
    /// from "Less motion": that one changes nothing here.
    #[serde(default = "sounds_on", deserialize_with = "lenient_sounds")]
    pub sounds: bool,
    /// How loud the sounds are.
    #[serde(default, deserialize_with = "lenient_loudness")]
    pub sound_loudness: crate::sound::Loudness,
    /// und looks for a newer version by itself, once a day. On by default.
    #[serde(default = "sounds_on", deserialize_with = "lenient_sounds")]
    pub auto_check_updates: bool,
    /// und installs a newer version by itself. Off by default: it asks.
    #[serde(default, deserialize_with = "lenient")]
    pub auto_install_updates: bool,
    /// Pre-releases (like 0.3.0-rc.1) are offered too. Off by default.
    #[serde(default, deserialize_with = "lenient")]
    pub include_prereleases: bool,
    /// The version the person said "Not now" to: it is not offered again.
    #[serde(default, deserialize_with = "lenient")]
    pub skipped_update: Option<String>,
    /// When und last looked for a newer version, in seconds since 1970.
    #[serde(default, deserialize_with = "lenient")]
    pub last_update_check: Option<u64>,
    /// Whether the desktop app manages the installed `und` command line tool
    /// (used to auto-sync the copied binary on Linux AppImage updates).
    #[serde(default, deserialize_with = "lenient")]
    pub cli_managed_by_app: bool,
    /// Keys this version does not know, perhaps written by a newer und.
    /// They are kept and written back on save, so nothing is lost.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
    /// Theme names this version does not know, as the file had them, with
    /// the theme read in their place. Written back on save while that
    /// theme is still the one chosen, so a newer und finds its theme.
    #[serde(skip)]
    pub unknown_themes: Vec<UnknownTheme>,
}

/// One yes: this agent (or this exact command) may explain the project in
/// this folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplainAllowed {
    /// The project folder, canonical (symlinks resolved).
    pub root: PathBuf,
    /// The known agent's id, or `"command"` for another command.
    pub agent: String,
    /// The exact words of another command; empty for a known agent.
    #[serde(default)]
    pub command: Vec<String>,
}

impl ExplainAllowed {
    /// The entry for `agent` in the folder `root`.
    pub fn of(root: &Path, agent: &agents::AgentCommand) -> Self {
        let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        match agent {
            agents::AgentCommand::Known { agent, .. } => Self {
                root,
                agent: agent.id.to_string(),
                command: Vec::new(),
            },
            agents::AgentCommand::Other(words) => Self {
                root,
                agent: "command".to_string(),
                command: words.clone(),
            },
        }
    }
}

/// Which coding agent explains the projects.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentChoice {
    /// The agent used last when it is still found, else the first found
    /// in the order of `agents::KNOWN`.
    #[default]
    Auto,
    /// A known agent, by its id (`agents::KnownAgent::id`).
    Known(String),
    /// "other command": the program and its arguments, one word each.
    Command(Vec<String>),
    /// No agent: und never spends tokens and shows the exact picture.
    Off,
}

/// When und may spend the agent's tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpendRule {
    /// Ask once for each project, and again for a different agent.
    #[default]
    AskOncePerProject,
    AskEveryTime,
    GoAhead,
}

/// The agent to name in a note the person copies for their agent: the one
/// that explained this project (`explained`, stored with the run), else
/// the one chosen in the settings, else none by name ("your agent").
pub fn note_agent(explained: Option<&str>, settings: &AppSettings) -> String {
    let known = |id: &str| {
        agents::KNOWN
            .iter()
            .find(|known| known.id == id)
            .map(|known| known.name.to_string())
    };
    let chosen = match &settings.agent {
        AgentChoice::Off => None,
        AgentChoice::Known(id) => known(id),
        AgentChoice::Command(words) => {
            (!words.is_empty()).then(|| agents::AgentCommand::Other(words.clone()).name())
        }
        AgentChoice::Auto => settings.last_agent.as_deref().and_then(known),
    };
    explained
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or(chosen.filter(|name| !name.is_empty()))
        .unwrap_or_else(|| "your agent".to_string())
}

/// The agent to run for these settings among the agents `found` on this
/// computer, or `None` when there is none to run.
pub fn chosen_agent(
    settings: &AppSettings,
    found: &[agents::Found],
) -> Option<agents::AgentCommand> {
    let found_id = |id: &str| found.iter().find(|agent| agent.agent.id == id);
    match &settings.agent {
        AgentChoice::Off => None,
        AgentChoice::Command(words) if words.is_empty() => None,
        AgentChoice::Command(words) => Some(agents::AgentCommand::Other(words.clone())),
        AgentChoice::Known(id) => found_id(id).cloned().map(Into::into),
        AgentChoice::Auto => settings
            .last_agent
            .as_deref()
            .and_then(found_id)
            .or_else(|| agents::KNOWN.iter().find_map(|known| found_id(known.id)))
            .cloned()
            .map(Into::into),
    }
}

/// A theme name in the settings file that this version does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTheme {
    /// `light_theme` or `dark_theme`.
    pub key: &'static str,
    /// The theme read in its place.
    pub read_as: ThemeId,
    /// The value as the file had it.
    pub value: serde_json::Value,
}

/// Reads a field without failing the whole file: a value this version
/// cannot read (from a newer und, or edited by hand) means the default.
fn lenient<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn sounds_on() -> bool {
    true
}

/// Reads "sounds" without failing the whole file: anything but `false`
/// (a hand-edited value, a word) leaves the sounds on.
fn lenient_sounds<'de, D>(deserializer: D) -> std::result::Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value != serde_json::Value::Bool(false))
}

/// Reads "sound_loudness" without failing the whole file: a value this
/// version does not know means quiet.
fn lenient_loudness<'de, D>(
    deserializer: D,
) -> std::result::Result<crate::sound::Loudness, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// Reads the imported themes of the settings file. A theme that an older
/// version saved has no part colors yet; they are derived from its other colors.
fn deserialize_imported_themes<'de, D>(
    deserializer: D,
) -> std::result::Result<Vec<ThemeTokens>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut themes = Vec::<ThemeTokens>::deserialize(deserializer)?;
    for theme in &mut themes {
        theme.fill_missing_part_colors();
    }
    Ok(themes)
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            light_theme: ThemeId::CoastalLinen,
            dark_theme: ThemeId::StaticNoir,
            mode_override: None,
            editor: EditorPreference::Auto,
            recent_projects: Vec::new(),
            imported_themes: Vec::new(),
            less_motion: false,
            agent: AgentChoice::Auto,
            spend: SpendRule::AskOncePerProject,
            last_agent: None,
            explain_allowed: Vec::new(),
            sounds: true,
            sound_loudness: crate::sound::Loudness::default(),
            auto_check_updates: true,
            auto_install_updates: false,
            include_prereleases: false,
            skipped_update: None,
            last_update_check: None,
            cli_managed_by_app: false,
            extra: serde_json::Map::new(),
            unknown_themes: Vec::new(),
        }
    }
}

impl AppSettings {
    /// `true` when the person said yes to `agent` explaining the project in
    /// `root`. Another agent, another command or another folder asks again.
    pub fn explain_allowed(&self, root: &Path, agent: &agents::AgentCommand) -> bool {
        self.explain_allowed
            .contains(&ExplainAllowed::of(root, agent))
    }

    /// Keeps the yes to `agent` explaining the project in `root`.
    pub fn allow_explain(&mut self, root: &Path, agent: &agents::AgentCommand) {
        let entry = ExplainAllowed::of(root, agent);
        if !self.explain_allowed.contains(&entry) {
            self.explain_allowed.push(entry);
        }
    }

    pub fn default_path() -> Option<PathBuf> {
        crate::config::folder().map(|dir| dir.join("settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        #[cfg_attr(test, allow(unused_mut))]
        let mut settings = Self::load_from(&path).unwrap_or_default();
        #[cfg(not(test))]
        settings.prune_recent_projects();
        settings
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("couldn't read {}", path.display()))?;
        Self::from_json(&raw).with_context(|| format!("{} isn't valid JSON", path.display()))
    }

    /// Reads settings. A theme name this version does not know reads as
    /// the default theme and is kept for the save; the other settings
    /// stay.
    pub fn from_json(raw: &str) -> Result<Self> {
        let mut value: serde_json::Value = serde_json::from_str(raw)?;
        let mut unknown_themes = Vec::new();
        if let Some(fields) = value.as_object_mut() {
            let defaults = Self::default();
            for (key, read_as) in [
                ("light_theme", defaults.light_theme),
                ("dark_theme", defaults.dark_theme),
            ] {
                let Some(field) = fields.get_mut(key) else {
                    continue;
                };
                if serde_json::from_value::<ThemeId>(field.clone()).is_err() {
                    let value = std::mem::replace(field, serde_json::to_value(&read_as)?);
                    unknown_themes.push(UnknownTheme {
                        key,
                        read_as,
                        value,
                    });
                }
            }
        }
        let mut settings: Self = serde_json::from_value(value)?;
        settings.unknown_themes = unknown_themes;
        Ok(settings)
    }

    /// The settings as they are saved, unknown theme names put back.
    pub fn to_json(&self) -> Result<String> {
        let mut value = serde_json::to_value(self)?;
        if let Some(fields) = value.as_object_mut() {
            for unknown in &self.unknown_themes {
                let now = match unknown.key {
                    "light_theme" => &self.light_theme,
                    _ => &self.dark_theme,
                };
                if *now == unknown.read_as {
                    fields.insert(unknown.key.to_string(), unknown.value.clone());
                }
            }
        }
        Ok(serde_json::to_string_pretty(&value)?)
    }

    #[allow(dead_code)]
    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::default_path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let body = self.to_json()?;
        crate::state::write_file_atomic(path, &body)
    }

    /// Schedules a debounced off-UI-thread write to `settings.json`
    /// (synchronous in `#[cfg(test)]` so tests stay deterministic).
    pub fn save_background(&self) {
        let Some(path) = Self::default_path() else {
            return;
        };
        #[cfg(test)]
        {
            let _ = self.save_to(&path);
        }
        #[cfg(not(test))]
        {
            static WRITER: std::sync::OnceLock<crate::state::DebouncedWriter> =
                std::sync::OnceLock::new();
            let writer = WRITER.get_or_init(|| {
                crate::state::DebouncedWriter::new(
                    "und-settings-writer",
                    std::time::Duration::from_millis(40),
                )
            });
            let snapshot = self.clone();
            writer.enqueue(path, move || snapshot.to_json().ok());
        }
    }

    /// Resolves the active `ThemeTokens` for the given OS appearance.
    pub fn resolve_theme(&self, system_mode: ThemeMode) -> ThemeTokens {
        let active_mode = self.mode_override.unwrap_or(system_mode);
        let id = match active_mode {
            ThemeMode::Light => &self.light_theme,
            ThemeMode::Dark => &self.dark_theme,
        };
        self.find_theme(id).unwrap_or_else(|| match active_mode {
            ThemeMode::Light => ThemeTokens::coastal_linen(),
            ThemeMode::Dark => ThemeTokens::static_noir(),
        })
    }

    pub fn find_theme(&self, id: &ThemeId) -> Option<ThemeTokens> {
        if let Some(builtin) = ThemeTokens::builtin(id) {
            return Some(builtin);
        }
        self.imported_themes.iter().find(|t| &t.id == id).cloned()
    }

    /// Selects a theme by ID, updating the preferred theme for its mode and
    /// switching the active mode immediately.
    pub fn select_theme(&mut self, id: ThemeId, mode: ThemeMode) {
        let key = match mode {
            ThemeMode::Light => {
                self.light_theme = id;
                "light_theme"
            }
            ThemeMode::Dark => {
                self.dark_theme = id;
                "dark_theme"
            }
        };
        // A theme picked here is saved, also when it is the one an
        // unknown name was read as.
        self.unknown_themes.retain(|unknown| unknown.key != key);
        self.mode_override = Some(mode);
    }

    /// Inserts or replaces an imported theme and activates it immediately.
    pub fn add_and_select_imported(&mut self, theme: ThemeTokens) {
        let id = theme.id.clone();
        let mode = theme.mode;
        if let Some(existing) = self.imported_themes.iter_mut().find(|t| t.id == id) {
            *existing = theme;
        } else {
            self.imported_themes.push(theme);
        }
        self.select_theme(id, mode);
    }

    /// Removes temporary scratch directories (such as `/private/var/folders/...`
    /// or `/tmp/...`) and folders that no longer exist from `recent_projects`.
    pub fn prune_recent_projects(&mut self) {
        self.recent_projects
            .retain(|item| !is_temporary_project_path(&item.path) && item.path.is_dir());
    }

    /// Records a project at the top of `recent_projects` (keeping at most 5 entries).
    pub fn record_recent_project(&mut self, entry: RecentProject) {
        self.recent_projects.retain(|item| item.path != entry.path);
        self.recent_projects.insert(0, entry);
        self.recent_projects.truncate(5);
    }

    /// Updates `explain_progress` on the recent project matching `path`.
    /// Returns `true` when an entry actually changed.
    pub fn update_recent_explain_progress(
        &mut self,
        path: &Path,
        progress: ExplainProgress,
    ) -> bool {
        let Some(item) = self
            .recent_projects
            .iter_mut()
            .find(|item| item.path == path)
        else {
            return false;
        };
        if item.explain_progress == progress {
            return false;
        }
        item.explain_progress = progress;
        true
    }
}

/// Global live theme and settings state shared across all GPUI windows.
pub struct ThemeStore {
    pub settings: AppSettings,
    pub system_mode: ThemeMode,
    pub active: ThemeTokens,
    pub use_glass: bool,
}

impl Global for ThemeStore {}

impl ThemeStore {
    pub fn new(settings: AppSettings, system_mode: ThemeMode, use_glass: bool) -> Self {
        crate::platform::set_less_motion(settings.less_motion);
        let active = settings.resolve_theme(system_mode);
        Self {
            settings,
            system_mode,
            active,
            use_glass,
        }
    }

    pub fn sync_system_appearance(&mut self, appearance: WindowAppearance) {
        self.system_mode = ThemeMode::from_window_appearance(appearance);
        if self.settings.mode_override.is_none() {
            self.active = self.settings.resolve_theme(self.system_mode);
        }
    }

    pub fn follow_system_appearance(&mut self) {
        self.settings.mode_override = None;
        self.active = self.settings.resolve_theme(self.system_mode);
        self.settings.save_background();
    }

    pub fn select_theme(&mut self, id: ThemeId, mode: ThemeMode) {
        self.settings.select_theme(id, mode);
        self.active = self.settings.resolve_theme(self.system_mode);
        self.settings.save_background();
    }

    pub fn import_theme(&mut self, theme: ThemeTokens) {
        self.settings.add_and_select_imported(theme);
        self.active = self.settings.resolve_theme(self.system_mode);
        self.settings.save_background();
    }

    pub fn set_less_motion(&mut self, on: bool) {
        self.settings.less_motion = on;
        crate::platform::set_less_motion(on);
        self.settings.save_background();
    }

    /// Sounds on or off, and how loud. Off closes the sound device.
    pub fn set_sounds(&mut self, on: bool, loudness: crate::sound::Loudness) {
        self.settings.sounds = on;
        self.settings.sound_loudness = loudness;
        crate::sound::settings(on, loudness);
        self.settings.save_background();
    }

    /// Which of the update choices is on.
    pub fn set_update_choice(&mut self, change: crate::updates::Choice) {
        change.apply(&mut self.settings);
        self.settings.save_background();
    }

    /// The person said "Not now" to this version, or und looked just now.
    pub fn set_skipped_update(&mut self, version: Option<String>) {
        self.settings.skipped_update = version;
        self.settings.save_background();
    }

    pub fn set_last_update_check(&mut self, seconds: u64) {
        self.settings.last_update_check = Some(seconds);
        self.settings.save_background();
    }

    pub fn set_cli_managed_by_app(&mut self, managed: bool) {
        self.settings.cli_managed_by_app = managed;
        self.settings.save_background();
    }

    pub fn set_editor(&mut self, editor: EditorPreference) {
        self.settings.editor = editor;
        self.settings.save_background();
    }

    pub fn record_recent_project(&mut self, entry: RecentProject) {
        #[cfg(not(test))]
        if is_temporary_project_path(&entry.path) {
            return;
        }
        self.settings.record_recent_project(entry);
        self.settings.save_background();
    }

    pub fn update_recent_explain_progress(&mut self, path: &Path, progress: ExplainProgress) {
        if self.settings.update_recent_explain_progress(path, progress) {
            self.settings.save_background();
        }
    }

    pub fn set_agent(&mut self, agent: AgentChoice) {
        self.settings.agent = agent;
        self.settings.save_background();
    }

    pub fn set_spend(&mut self, spend: SpendRule) {
        self.settings.spend = spend;
        self.settings.save_background();
    }

    /// Keeps `id` as the agent used last, after a run.
    pub fn set_last_agent(&mut self, id: &str) {
        self.settings.last_agent = Some(id.to_string());
        self.settings.save_background();
    }

    /// See [`AppSettings::explain_allowed`].
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the offer reads the settings it is given")
    )]
    pub fn explain_allowed(&self, root: &Path, agent: &agents::AgentCommand) -> bool {
        self.settings.explain_allowed(root, agent)
    }

    /// Keeps the yes in the person's settings file, never in the project.
    pub fn allow_explain(&mut self, root: &Path, agent: &agents::AgentCommand) {
        self.settings.allow_explain(root, agent);
        self.settings.save_background();
    }
}

/// Returns `true` when `path` lives inside an OS temporary/scratch directory
/// that should never appear in the user's recent-projects list.
pub fn is_temporary_project_path(path: &Path) -> bool {
    let temp_dir = std::env::temp_dir();
    if !temp_dir.as_os_str().is_empty() && path.starts_with(&temp_dir) {
        return true;
    }
    let raw = path.to_string_lossy();
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("/private/var/folders/")
        || lower.starts_with("/var/folders/")
        || lower.starts_with("/tmp/")
        || lower.starts_with("/private/tmp/")
        || lower.contains("\\appdata\\local\\temp\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_names_the_agent_that_ran_then_the_chosen_one() {
        let with = |agent: AgentChoice, last: Option<&str>| AppSettings {
            agent,
            last_agent: last.map(str::to_string),
            ..AppSettings::default()
        };
        // The agent stored with the run wins, whatever is chosen now.
        assert_eq!(
            note_agent(
                Some("Fake Agent"),
                &with(AgentChoice::Known("claude".into()), None)
            ),
            "Fake Agent"
        );
        // No run yet: the chosen agent, by its name on screen.
        assert_eq!(
            note_agent(None, &with(AgentChoice::Known("codex".into()), None)),
            "Codex"
        );
        assert_eq!(
            note_agent(
                None,
                &with(
                    AgentChoice::Command(vec!["/opt/bin/fake-agent".into(), "-p".into()]),
                    None
                )
            ),
            "fake-agent"
        );
        assert_eq!(
            note_agent(None, &with(AgentChoice::Auto, Some("codex"))),
            "Codex"
        );
        // Nothing to name: no agent named Claude Code by default.
        for settings in [
            with(AgentChoice::Auto, None),
            with(AgentChoice::Off, None),
            with(AgentChoice::Command(Vec::new()), None),
        ] {
            assert_eq!(note_agent(Some("  "), &settings), "your agent");
        }
    }

    #[test]
    fn old_settings_without_the_agent_load_with_the_defaults() {
        let folder = std::env::temp_dir().join(format!("und-settings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.json");
        std::fs::write(
            &path,
            r#"{"light_theme":"coastal_linen","dark_theme":"static_noir","editor":"zed"}"#,
        )
        .unwrap();
        let loaded = AppSettings::load_from(&path).unwrap();
        assert_eq!(loaded.editor, EditorPreference::Zed);
        assert_eq!(loaded.agent, AgentChoice::Auto);
        assert_eq!(loaded.spend, SpendRule::AskOncePerProject);
        assert_eq!(loaded.last_agent, None);
        assert!(loaded.explain_allowed.is_empty());
        // And the new fields come back as saved.
        let mut saved = loaded;
        saved.agent = AgentChoice::Command(vec!["/opt/agent".into(), "--json".into()]);
        saved.spend = SpendRule::GoAhead;
        saved.last_agent = Some("codex".into());
        saved.save_to(&path).unwrap();
        let again = AppSettings::load_from(&path).unwrap();
        assert_eq!(again.agent, saved.agent);
        assert_eq!(again.spend, SpendRule::GoAhead);
        assert_eq!(again.last_agent.as_deref(), Some("codex"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_yes_to_explain_holds_for_one_folder_and_one_agent() {
        let base = std::env::temp_dir().join(format!("und-allow-{}", std::process::id()));
        let project = base.join("project");
        let other = base.join("other");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let claude = agents::AgentCommand::Known {
            agent: agents::known("claude").unwrap(),
            path: PathBuf::from("/opt/claude"),
        };
        let codex = agents::AgentCommand::Known {
            agent: agents::known("codex").unwrap(),
            path: PathBuf::from("/opt/codex"),
        };
        let command = agents::AgentCommand::Other(vec!["/opt/agent".into(), "--json".into()]);
        let mut settings = AppSettings::default();
        assert!(!settings.explain_allowed(&project, &claude));
        settings.allow_explain(&project, &claude);
        settings.allow_explain(&project, &claude);
        assert_eq!(settings.explain_allowed.len(), 1);
        assert!(settings.explain_allowed(&project, &claude));
        // Another agent, another folder: ask again.
        assert!(!settings.explain_allowed(&project, &codex));
        assert!(!settings.explain_allowed(&other, &claude));
        // The same folder through a symlink is the same project.
        #[cfg(unix)]
        {
            let link = base.join("link");
            std::os::unix::fs::symlink(&project, &link).unwrap();
            assert!(settings.explain_allowed(&link, &claude));
        }
        // Another command, even by one word, asks again.
        settings.allow_explain(&project, &command);
        assert!(settings.explain_allowed(&project, &command));
        let changed = agents::AgentCommand::Other(vec!["/opt/agent".into()]);
        assert!(!settings.explain_allowed(&project, &changed));
        // The yeses are saved with the settings.
        let path = base.join("settings.json");
        settings.save_to(&path).unwrap();
        let again = AppSettings::load_from(&path).unwrap();
        assert!(again.explain_allowed(&project, &claude));
        assert!(again.explain_allowed(&project, &command));
        // The store keeps the yes in the settings.
        let mut store = ThemeStore::new(AppSettings::default(), ThemeMode::Dark, false);
        store.allow_explain(&project, &codex);
        assert!(store.explain_allowed(&project, &codex));
        assert!(!store.explain_allowed(&project, &claude));
        let _ = std::fs::remove_dir_all(&base);
    }

    fn found(id: &str) -> agents::Found {
        agents::Found {
            agent: agents::known(id).unwrap(),
            path: PathBuf::from(format!("/opt/{id}")),
            version: None,
        }
    }

    fn run_id(command: Option<agents::AgentCommand>) -> Option<String> {
        command.map(|command| match command {
            agents::AgentCommand::Known { agent, .. } => agent.id.to_string(),
            agents::AgentCommand::Other(words) => words.join(" "),
        })
    }

    #[test]
    fn the_chosen_agent_follows_the_settings() {
        let mut settings = AppSettings::default();
        let both = [found("codex"), found("claude")];
        // Auto: the first found in the order of KNOWN.
        assert_eq!(
            run_id(chosen_agent(&settings, &both)).as_deref(),
            Some("claude")
        );
        // Auto: the one used last, while it is found.
        settings.last_agent = Some("codex".into());
        assert_eq!(
            run_id(chosen_agent(&settings, &both)).as_deref(),
            Some("codex")
        );
        assert_eq!(
            run_id(chosen_agent(&settings, &[found("claude")])).as_deref(),
            Some("claude")
        );
        assert_eq!(chosen_agent(&settings, &[]).map(|_| ()), None);
        // A known agent only when it is found.
        settings.agent = AgentChoice::Known("codex".into());
        assert_eq!(
            run_id(chosen_agent(&settings, &both)).as_deref(),
            Some("codex")
        );
        assert!(chosen_agent(&settings, &[found("claude")]).is_none());
        // Off: none.
        settings.agent = AgentChoice::Off;
        assert!(chosen_agent(&settings, &both).is_none());
        // Another command: the command, found or not.
        settings.agent = AgentChoice::Command(vec!["/opt/mine".into(), "-q".into()]);
        assert_eq!(
            run_id(chosen_agent(&settings, &[])).as_deref(),
            Some("/opt/mine -q")
        );
    }

    #[test]
    fn sounds_are_on_and_quiet_unless_turned_off_and_less_motion_keeps_them() {
        use crate::sound::Loudness;
        let older: AppSettings = serde_json::from_str(
            r#"{ "light_theme": "coastal_linen", "dark_theme": "static_noir", "less_motion": true }"#,
        )
        .unwrap();
        assert!(older.less_motion);
        assert!(
            older.sounds,
            "a settings file from before sounds has them on"
        );
        assert_eq!(older.sound_loudness, Loudness::Quiet);

        let off = AppSettings {
            sounds: false,
            sound_loudness: Loudness::Loud,
            ..AppSettings::default()
        };
        let saved = serde_json::to_string(&off).unwrap();
        assert!(saved.contains(r#""sound_loudness":"loud""#), "{saved}");
        let read: AppSettings = serde_json::from_str(&saved).unwrap();
        assert_eq!((read.sounds, read.sound_loudness), (false, Loudness::Loud));
    }

    #[test]
    fn a_hand_edited_agent_value_keeps_the_other_settings() {
        let raw = r#"{ "light_theme": "coastal_linen", "dark_theme": "static_noir",
                       "less_motion": true, "agent": { "robot": 3 }, "spend": "sometimes",
                       "last_agent": 7, "explain_allowed": "all" }"#;
        let read = AppSettings::from_json(raw).unwrap();
        assert!(read.less_motion);
        assert_eq!(read.agent, AgentChoice::Auto);
        assert_eq!(read.spend, SpendRule::AskOncePerProject);
        assert_eq!(read.last_agent, None);
        assert!(read.explain_allowed.is_empty());
    }

    #[test]
    fn the_update_settings_start_as_the_issue_says_and_come_from_older_files() {
        let older = AppSettings::from_json(
            r#"{ "light_theme": "coastal_linen", "dark_theme": "static_noir" }"#,
        )
        .unwrap();
        assert!(older.auto_check_updates, "und checks once a day by default");
        assert!(!older.auto_install_updates, "it asks first by default");
        assert!(
            !older.include_prereleases,
            "pre-releases are skipped by default"
        );
        assert_eq!(older.skipped_update, None);
        assert_eq!(older.last_update_check, None);
        assert!(!older.cli_managed_by_app);
    }

    #[test]
    fn the_update_settings_are_saved_and_read_back() {
        let chosen = AppSettings {
            auto_check_updates: false,
            auto_install_updates: true,
            include_prereleases: true,
            skipped_update: Some("0.3.0".to_string()),
            last_update_check: Some(1_800_000_000),
            cli_managed_by_app: true,
            ..AppSettings::default()
        };
        let saved = serde_json::to_string(&chosen).unwrap();
        let read: AppSettings = serde_json::from_str(&saved).unwrap();
        assert_eq!(read, chosen);
    }

    #[test]
    fn a_hand_edited_update_value_keeps_the_other_settings_and_unknown_keys() {
        let raw = r#"{ "light_theme": "coastal_linen", "dark_theme": "static_noir",
                       "less_motion": true,
                       "auto_check_updates": "sometimes", "auto_install_updates": 7,
                       "include_prereleases": {"x": 1}, "skipped_update": 3,
                       "last_update_check": "yesterday",
                       "update_channel": "nightly" }"#;
        let read = AppSettings::from_json(raw).unwrap();
        assert!(read.less_motion);
        assert!(
            read.auto_check_updates,
            "an unreadable value means the default"
        );
        assert!(!read.auto_install_updates);
        assert!(!read.include_prereleases);
        assert_eq!(read.skipped_update, None);
        assert_eq!(read.last_update_check, None);
        let saved = serde_json::to_string(&read).unwrap();
        assert!(saved.contains(r#""update_channel":"nightly""#), "{saved}");
    }

    #[test]
    fn a_hand_edited_sound_value_keeps_the_other_settings() {
        use crate::sound::Loudness;
        for (loudness, sounds) in [(r#""max""#, r#""yes""#), (r#""Loud""#, "1"), ("3", "null")] {
            let raw = format!(
                r#"{{ "light_theme": "coastal_linen", "dark_theme": "static_noir",
                     "mode_override": "dark", "less_motion": true,
                     "sounds": {sounds}, "sound_loudness": {loudness} }}"#
            );
            let read: AppSettings = serde_json::from_str(&raw).expect(&raw);
            assert!(read.less_motion, "{raw}");
            assert_eq!(read.mode_override, Some(ThemeMode::Dark), "{raw}");
            assert_eq!(read.sound_loudness, Loudness::Quiet, "{raw}");
            assert!(read.sounds, "{raw}");
        }
    }

    #[test]
    fn an_unknown_theme_reads_as_the_default_and_is_written_back() {
        let raw = r#"{ "light_theme": "aurora_mist", "dark_theme": { "made_later": 2 },
                       "mode_override": "dark", "less_motion": true, "sounds": false }"#;
        let read = AppSettings::from_json(raw).unwrap();
        assert_eq!(read.light_theme, ThemeId::CoastalLinen);
        assert_eq!(read.dark_theme, ThemeId::StaticNoir);
        assert_eq!(read.mode_override, Some(ThemeMode::Dark));
        assert!(read.less_motion);
        assert!(!read.sounds);
        assert_eq!(read.resolve_theme(ThemeMode::Light).id, ThemeId::StaticNoir);

        let saved: serde_json::Value = serde_json::from_str(&read.to_json().unwrap()).unwrap();
        assert_eq!(saved["light_theme"], serde_json::json!("aurora_mist"));
        assert_eq!(saved["dark_theme"], serde_json::json!({ "made_later": 2 }));
        assert_eq!(saved["less_motion"], serde_json::json!(true));

        // A theme the person picks here is saved in its place.
        let mut picked = read;
        picked.select_theme(ThemeId::AlpineMilk, ThemeMode::Light);
        let saved: serde_json::Value = serde_json::from_str(&picked.to_json().unwrap()).unwrap();
        assert_eq!(saved["light_theme"], serde_json::json!("alpine_milk"));
        assert_eq!(saved["dark_theme"], serde_json::json!({ "made_later": 2 }));
        let again = AppSettings::from_json(&picked.to_json().unwrap()).unwrap();
        assert_eq!(again.light_theme, ThemeId::AlpineMilk);

        // Picking the very theme the unknown name was read as saves it too.
        picked.select_theme(ThemeId::StaticNoir, ThemeMode::Dark);
        let saved: serde_json::Value = serde_json::from_str(&picked.to_json().unwrap()).unwrap();
        assert_eq!(saved["dark_theme"], serde_json::json!("static_noir"));
        assert!(picked.unknown_themes.is_empty());
    }

    #[test]
    fn a_key_this_version_does_not_know_survives_a_save() {
        let dir =
            std::env::temp_dir().join(format!("und-gpui-settings-extra-{}", std::process::id()));
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            r#"{ "light_theme": "coastal_linen", "dark_theme": "static_noir",
                 "from_a_newer_und": { "kept": [1, 2] } }"#,
        )
        .unwrap();
        let mut settings = AppSettings::load_from(&path).unwrap();
        settings.less_motion = true;
        settings.save_to(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(
            saved["from_a_newer_und"],
            serde_json::json!({ "kept": [1, 2] })
        );
        assert_eq!(saved["less_motion"], serde_json::json!(true));
        assert!(saved.get("extra").is_none(), "{saved}");
    }

    #[test]
    fn all_six_builtin_themes_exist_with_expected_modes() {
        for id in ThemeId::builtin_light() {
            let theme = ThemeTokens::builtin(&id).expect("builtin light theme");
            assert_eq!(theme.mode, ThemeMode::Light);
            assert!(theme.is_builtin);
        }
        for id in ThemeId::builtin_dark() {
            let theme = ThemeTokens::builtin(&id).expect("builtin dark theme");
            assert_eq!(theme.mode, ThemeMode::Dark);
            assert!(theme.is_builtin);
        }
    }

    #[test]
    fn pen_board_hex_fidelity_static_noir_and_coastal_linen() {
        let noir = ThemeTokens::static_noir();
        assert_eq!(noir.canvas_bg, 0x0B0B10);
        assert_eq!(noir.surface_primary, 0x13131A);
        assert_eq!(noir.surface_sheet, 0x14141C);
        assert_eq!(noir.surface_code, 0x0C0C12);
        assert_eq!(noir.text_primary, 0xF4F6FA);
        assert_eq!(noir.accent_incoming, 0xE5B567);
        assert_eq!(noir.accent_outgoing, 0x6BA8EB);
        assert_eq!(noir.swatch_bg, 0x0D0D12);

        let linen = ThemeTokens::coastal_linen();
        assert_eq!(linen.popover_bg, 0xFAF8F4);
        assert_eq!(linen.surface_sheet, 0xFCFBF8);
        assert_eq!(linen.surface_code, 0xF5F3EC);
        assert_eq!(linen.text_primary, 0x14171F);
        assert_eq!(linen.accent_incoming, 0xC27803);
        assert_eq!(linen.accent_outgoing, 0x2563EB);
        assert_eq!(linen.swatch_bg, 0xF3F0E9);
    }

    #[test]
    fn a_theme_saved_with_a_color_that_is_no_longer_used_still_loads() {
        // Imported themes are kept in the settings file. One that an
        // older version saved still names the `surface_tray` color.
        let theme = ThemeTokens::static_noir();
        let mut saved = serde_json::to_value(&theme).unwrap();
        assert!(saved.get("surface_tray").is_none());
        saved["surface_tray"] = serde_json::json!(0x0E0F15);
        let loaded: ThemeTokens = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded, theme);
    }

    fn part_colors(theme: &ThemeTokens) -> [u32; 5] {
        [
            theme.accent_web_app,
            theme.accent_server,
            theme.accent_bridge,
            theme.accent_warning,
            theme.accent_claim,
        ]
    }

    #[test]
    fn every_builtin_theme_has_four_readable_part_colors_that_differ() {
        use crate::theme_import::{
            color_distance, contrast_ratio, PART_COLOR_MIN_CONTRAST, PART_COLOR_MIN_DISTANCE,
        };
        for id in ThemeId::builtin_light()
            .into_iter()
            .chain(ThemeId::builtin_dark())
        {
            let theme = ThemeTokens::builtin(&id).expect("builtin theme");
            let parts = part_colors(&theme);
            for color in parts {
                assert!(
                    contrast_ratio(color, theme.canvas_bg) >= PART_COLOR_MIN_CONTRAST,
                    "{}: {color:06X} is hard to read on the canvas",
                    theme.name
                );
                // The claim is red on purpose, like an error: only the
                // accent must stay apart from it.
                let others = if color == theme.accent_claim {
                    vec![theme.accent_primary]
                } else {
                    vec![theme.accent_primary, theme.accent_danger]
                };
                for other in others {
                    assert!(
                        color_distance(color, other) >= PART_COLOR_MIN_DISTANCE,
                        "{}: {color:06X} is too close to {other:06X}",
                        theme.name
                    );
                }
            }
            for (i, a) in parts.iter().enumerate() {
                for b in &parts[..i] {
                    assert!(
                        color_distance(*a, *b) >= PART_COLOR_MIN_DISTANCE,
                        "{}: {a:06X} is too close to {b:06X}",
                        theme.name
                    );
                }
            }
        }
    }

    #[test]
    fn the_default_dark_theme_has_the_chosen_part_colors() {
        let noir = ThemeTokens::static_noir();
        assert_eq!(noir.accent_web_app, 0xA6B4DC);
        assert_eq!(noir.accent_server, 0xD9BA92);
        assert_eq!(noir.accent_bridge, 0x7DCFE8);
        assert_eq!(noir.accent_warning, 0xD9A04A);
        assert_eq!(noir.accent_claim, 0xE2705C);
    }

    #[test]
    fn an_imported_theme_saved_before_the_part_colors_existed_still_loads() {
        use crate::theme_import::{color_distance, contrast_ratio, PART_COLOR_MIN_DISTANCE};
        let mut theme = ThemeTokens::static_noir();
        theme.id = ThemeId::Custom("old".to_string());
        theme.is_builtin = false;
        let mut saved = serde_json::to_value(&theme).unwrap();
        for key in [
            "accent_web_app",
            "accent_server",
            "accent_bridge",
            "accent_warning",
            "accent_claim",
        ] {
            saved.as_object_mut().unwrap().remove(key).unwrap();
        }
        let settings: AppSettings = serde_json::from_value(serde_json::json!({
            "light_theme": "coastal_linen",
            "dark_theme": "static_noir",
            "imported_themes": [saved],
        }))
        .unwrap();

        let loaded = &settings.imported_themes[0];
        let parts = part_colors(loaded);
        assert!(parts.iter().all(|&color| color != 0));
        for (i, a) in parts.iter().enumerate() {
            assert!(contrast_ratio(*a, loaded.canvas_bg) >= 4.5);
            for b in &parts[..i] {
                assert!(color_distance(*a, *b) >= PART_COLOR_MIN_DISTANCE);
            }
        }
        // Everything else is read as it was saved.
        let mut expected = theme.clone();
        expected.accent_web_app = loaded.accent_web_app;
        expected.accent_server = loaded.accent_server;
        expected.accent_bridge = loaded.accent_bridge;
        expected.accent_warning = loaded.accent_warning;
        expected.accent_claim = loaded.accent_claim;
        assert_eq!(loaded, &expected);
    }

    #[test]
    fn settings_round_trip_and_system_sync() {
        let temp_dir =
            std::env::temp_dir().join(format!("und-gpui-settings-test-{}", std::process::id()));
        let path = temp_dir.join("settings.json");

        let mut settings = AppSettings::default();
        assert_eq!(
            settings.resolve_theme(ThemeMode::Light).id,
            ThemeId::CoastalLinen
        );
        assert_eq!(
            settings.resolve_theme(ThemeMode::Dark).id,
            ThemeId::StaticNoir
        );

        settings.select_theme(ThemeId::VelvetDusk, ThemeMode::Dark);
        settings.editor = EditorPreference::Zed;
        settings.record_recent_project(RecentProject {
            path: PathBuf::from("/tmp/sample-repo"),
            name: "sample-repo".to_string(),
            summary: "It holds a web app made with React.".to_string(),
            file_count: 18,
            code_file_count: 14,
            opened_at: Some(1_764_500_000),
            explain_progress: ExplainProgress::Saved,
        });
        settings.save_to(&path).expect("save settings");

        let loaded = AppSettings::load_from(&path).expect("load settings");
        assert_eq!(loaded, settings);
        assert_eq!(
            loaded.recent_projects[0].explain_progress,
            ExplainProgress::Saved
        );
        assert_eq!(
            loaded.resolve_theme(ThemeMode::Light).id,
            ThemeId::VelvetDusk
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn recent_project_explain_progress_defaults_on_legacy_json_and_updates() {
        let legacy = r#"{
            "light_theme": "coastal_linen",
            "dark_theme": "static_noir",
            "recent_projects": [{
                "path": "/tmp/legacy-repo",
                "name": "legacy-repo",
                "summary": "it has a web app",
                "file_count": 5,
                "code_file_count": 4
            }, {
                "path": "/tmp/future-repo",
                "name": "future-repo",
                "summary": "",
                "file_count": 2,
                "code_file_count": 2,
                "explain_progress": "some_future_state"
            }]
        }"#;
        let mut settings = AppSettings::from_json(legacy).expect("legacy JSON loads");
        assert_eq!(
            settings.recent_projects[0].explain_progress,
            ExplainProgress::None
        );
        assert_eq!(
            settings.recent_projects[1].explain_progress,
            ExplainProgress::None
        );

        let repo = PathBuf::from("/tmp/legacy-repo");
        assert!(settings.update_recent_explain_progress(&repo, ExplainProgress::Paused));
        assert!(!settings.update_recent_explain_progress(&repo, ExplainProgress::Paused));
        assert_eq!(
            settings.recent_projects[0].explain_progress,
            ExplainProgress::Paused
        );
        assert!(settings.update_recent_explain_progress(&repo, ExplainProgress::Saved));
        assert_eq!(
            settings.recent_projects[0].explain_progress,
            ExplainProgress::Saved
        );
        assert!(!settings
            .update_recent_explain_progress(Path::new("/tmp/not-in-list"), ExplainProgress::Saved));

        let saved = settings.to_json().expect("serialize");
        let reloaded = AppSettings::from_json(&saved).expect("round-trip");
        assert_eq!(
            reloaded.recent_projects[0].explain_progress,
            ExplainProgress::Saved
        );
    }

    #[test]
    fn temporary_project_paths_are_detected_and_pruned() {
        assert!(is_temporary_project_path(Path::new(
            "/private/var/folders/ab/cd/T/und-qa-capture-1/webapp"
        )));
        assert!(is_temporary_project_path(Path::new(
            "/var/folders/ab/cd/T/scratch"
        )));
        assert!(is_temporary_project_path(Path::new("/tmp/ephemeral-repo")));
        assert!(!is_temporary_project_path(Path::new(
            "/Users/someone/Code/godspeed"
        )));

        let mut settings = AppSettings::default();
        settings.record_recent_project(RecentProject {
            path: PathBuf::from("/private/var/folders/ab/cd/T/und-qa-capture/webapp"),
            name: "webapp".to_string(),
            summary: String::new(),
            file_count: 4,
            code_file_count: 4,
            opened_at: None,
            explain_progress: ExplainProgress::None,
        });
        settings.prune_recent_projects();
        assert!(settings.recent_projects.is_empty());
    }
}
