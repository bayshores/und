//! Metallic-shine agent brand logos and UI-layer agent connection snapshot.
//!
//! Pre-bakes straight-alpha BGRA8 `48×48` [`gpui::RenderImage`] sprite banks per
//! `(AgentBrand, ThemeMode, muted_tint)`:
//! - **Connected / Working / Ready**: 36-frame `Arc<RenderImage>` (~324 KB RAM).
//!   Frame `0` is the pristine brand mark (Codex re-tinted `#F0F0F2` in Dark /
//!   `#18181B` in Light; Claude coral with crisp dark eyes; Antigravity 4-color
//!   gradient). Frames `1..=35` sweep a `32°` diagonal Gaussian specular glint
//!   and subtle pearlescent shoulder strictly across pixels with `alpha > 0`,
//!   preserving exact source alpha with zero outside bleed.
//! - **Disconnected**: 1-frame etched monochrome silhouette tinted to
//!   `theme.text_muted` (~0.60 alpha, keeping Claude's eyes legible).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    canvas, div, px, Animation, AnimationExt, AnyElement, App, Corners, Global, IntoElement,
    ParentElement, RenderImage, SharedString, Styled, Window,
};
use image::imageops::FilterType;
use image::{Frame, ImageBuffer, Rgba, RgbaImage};
use und_core::agent_status::{
    self, AgentBrand as CoreAgentBrand, AgentConnectionState, LiveMcpSession, McpConfigured,
};
use und_core::agents::Found;

use crate::assets::{
    AGENT_LOGO_ANTIGRAVITY_BYTES, AGENT_LOGO_CLAUDE_BYTES, AGENT_LOGO_CODEX_BYTES,
};
use crate::platform;
use crate::theme::{chosen_agent, AgentChoice, AppSettings, ThemeMode, ThemeTokens};

/// Total frames in the pre-baked metallic shine sprite sheet (`0` = resting,
/// `1..=35` = diagonal specular sweep).
pub const SHINE_FRAME_COUNT: usize = 36;
/// Baked physical pixel dimension (`48×48` for crisp 2x/3x Retina rendering at
/// `18×18`–`22×22` logical pixels).
const BAKED_SIZE: u32 = 48;
/// Duration of one-shot metallic glint (hover or quiet 5s connected pulse).
pub const SHINE_ONE_SHOT_MS: u64 = 850;
/// Duration of continuous sweep while an agent is actively working.
pub const SHINE_WORKING_MS: u64 = 1100;
/// Quiet cadence between connected metallic glints (0 FPS during rest).
pub const SHINE_CONNECTED_CADENCE_MS: u64 = 5000;
/// Cooldown between hover-triggered metallic glints.
pub const SHINE_HOVER_COOLDOWN_MS: u64 = 1200;

/// Supported coding-agent visual brands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentBrand {
    Claude,
    Codex,
    Antigravity,
}

impl AgentBrand {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Antigravity];

    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }

    pub fn lowercase_name(self) -> &'static str {
        match self {
            Self::Claude => "claude code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    /// Whether `und` can invoke this agent directly in-app (`und_core::agents::KNOWN`).
    pub fn can_run_in_app(self) -> bool {
        matches!(self, Self::Claude | Self::Codex)
    }

    /// Converts this UI brand to the corresponding [`und_core::agent_status::AgentBrand`].
    pub fn to_core(self) -> CoreAgentBrand {
        match self {
            Self::Claude => CoreAgentBrand::Claude,
            Self::Codex => CoreAgentBrand::Codex,
            Self::Antigravity => CoreAgentBrand::Antigravity,
        }
    }

    /// Maps an [`und_core::agent_status::AgentBrand`] into a known UI brand.
    pub fn from_core(brand: &CoreAgentBrand) -> Option<Self> {
        match brand {
            CoreAgentBrand::Claude => Some(Self::Claude),
            CoreAgentBrand::Codex => Some(Self::Codex),
            CoreAgentBrand::Antigravity => Some(Self::Antigravity),
            CoreAgentBrand::Custom(name) => Self::from_id(name),
        }
    }

    /// Maps an agent ID, CLI binary name, or MCP client name to a brand.
    pub fn from_id(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        let name = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        if name.starts_with("claude") || name.contains("anthropic") {
            Some(Self::Claude)
        } else if name.starts_with("codex") || name.contains("openai") || name.contains("chatgpt") {
            Some(Self::Codex)
        } else if name.starts_with("antigravity")
            || name == "agy"
            || name.starts_with("agy-")
            || name.contains("gemini")
        {
            Some(Self::Antigravity)
        } else {
            None
        }
    }

    pub fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Claude => AGENT_LOGO_CLAUDE_BYTES,
            Self::Codex => AGENT_LOGO_CODEX_BYTES,
            Self::Antigravity => AGENT_LOGO_ANTIGRAVITY_BYTES,
        }
    }
}

/// Visual connection and activity state of an agent badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentBadgeState {
    Connected,
    Working,
    Ready,
    Disconnected,
}

impl AgentBadgeState {
    pub fn status_word(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Working => "working",
            Self::Ready => "ready",
            Self::Disconnected => "not connected",
        }
    }

    pub fn is_colored(self) -> bool {
        !matches!(self, Self::Disconnected)
    }
}

/// Per-brand row displayed in the Settings `ai & agents` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOverviewRow {
    pub brand: AgentBrand,
    pub state: AgentBadgeState,
    pub installed: bool,
    pub mcp_configured: bool,
    pub is_selected: bool,
    pub version: Option<String>,
    pub can_run_in_app: bool,
}

/// Complete UI-layer snapshot consumed by the toolbar pill and Settings overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSnapshot {
    pub active_brand: AgentBrand,
    pub active_state: AgentBadgeState,
    pub custom_command: Option<String>,
    pub is_off: bool,
    pub rows: Vec<AgentOverviewRow>,
}

impl AgentSnapshot {
    /// Compact lowercase hover status label for the toolbar pill.
    pub fn hover_label(&self) -> String {
        if self.is_off || self.active_state == AgentBadgeState::Disconnected {
            "not connected".to_string()
        } else {
            format!(
                "{} · {}",
                self.active_brand.lowercase_name(),
                self.active_state.status_word()
            )
        }
    }

    /// Display name of the currently active agent for Settings summary.
    pub fn active_display_name(&self) -> String {
        if self.is_off {
            "No agent".to_string()
        } else if let Some(cmd) = &self.custom_command {
            cmd.clone()
        } else {
            self.active_brand.display_name().to_string()
        }
    }
}

/// Inputs used by [`resolve_agent_snapshot`] to combine settings, local CLI
/// detection, read-only MCP config checks, live MCP sessions, and in-app work.
#[derive(Debug, Clone, Default)]
pub struct AgentStatusInputs<'a> {
    pub found: Option<&'a [Found]>,
    pub antigravity_installed: bool,
    pub mcp_configured: McpConfigured,
    pub live_sessions: &'a [LiveMcpSession],
    pub in_app_working: bool,
    pub recent_trail_active: bool,
    pub trail_connected_recently: bool,
}

/// Pure snapshot resolver combining `AppSettings`, detected `FoundAgents`,
/// Antigravity CLI detection, read-only MCP config status, live MCP leases,
/// in-app explain/change work, and live `AgentTrail` activity.
pub fn resolve_agent_snapshot(
    settings: &AppSettings,
    inputs: &AgentStatusInputs<'_>,
) -> AgentSnapshot {
    let found_slice = inputs.found.unwrap_or(&[]);
    let is_off = matches!(settings.agent, AgentChoice::Off);
    let custom_command = match &settings.agent {
        AgentChoice::Command(words) => words.first().map(|program| {
            program
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(program)
                .to_string()
        }),
        _ => None,
    };

    let selected_brand = match &settings.agent {
        AgentChoice::Off => None,
        AgentChoice::Known(id) => AgentBrand::from_id(id),
        AgentChoice::Command(words) => words
            .first()
            .and_then(|prog| AgentBrand::from_id(prog))
            .or(Some(AgentBrand::Claude)),
        AgentChoice::Auto => chosen_agent(settings, found_slice)
            .and_then(|cmd| match cmd {
                und_core::agents::AgentCommand::Known { agent, .. } => {
                    AgentBrand::from_id(agent.id)
                }
                und_core::agents::AgentCommand::Other(words) => {
                    words.first().and_then(|p| AgentBrand::from_id(p))
                }
            })
            .or_else(|| {
                found_slice
                    .iter()
                    .find_map(|f| AgentBrand::from_id(f.agent.id))
            }),
    };

    // Live MCP sessions are pre-sorted with project matches and actively
    // working sessions first.
    let live_project_brand = inputs
        .live_sessions
        .iter()
        .find(|session| session.project_match)
        .and_then(|session| AgentBrand::from_core(&session.brand));
    let live_any_brand = inputs
        .live_sessions
        .iter()
        .find_map(|session| AgentBrand::from_core(&session.brand));
    let selected_has_live = selected_brand.is_some_and(|brand| {
        inputs
            .live_sessions
            .iter()
            .any(|session| AgentBrand::from_core(&session.brand) == Some(brand))
    });

    let first_ready_brand = AgentBrand::ALL.into_iter().find(|&brand| {
        let installed = match brand {
            AgentBrand::Antigravity => inputs.antigravity_installed,
            AgentBrand::Claude | AgentBrand::Codex => found_slice
                .iter()
                .any(|f| AgentBrand::from_id(f.agent.id) == Some(brand)),
        };
        installed || inputs.mcp_configured.is_configured(&brand.to_core())
    });

    let active_brand = if is_off {
        selected_brand.unwrap_or(AgentBrand::Claude)
    } else if inputs.in_app_working {
        selected_brand
            .or(live_project_brand)
            .or(live_any_brand)
            .unwrap_or(AgentBrand::Claude)
    } else if selected_has_live {
        selected_brand.unwrap_or(AgentBrand::Claude)
    } else if let Some(brand) = live_project_brand {
        brand
    } else if matches!(settings.agent, AgentChoice::Auto) {
        live_any_brand
            .or(selected_brand)
            .or(first_ready_brand)
            .unwrap_or(AgentBrand::Claude)
    } else {
        selected_brand
            .or(live_any_brand)
            .or(first_ready_brand)
            .unwrap_or(AgentBrand::Claude)
    };

    let mut rows = Vec::with_capacity(AgentBrand::ALL.len());

    for brand in AgentBrand::ALL {
        let matched = found_slice
            .iter()
            .find(|f| AgentBrand::from_id(f.agent.id) == Some(brand));
        let installed = match brand {
            AgentBrand::Antigravity => inputs.antigravity_installed,
            AgentBrand::Claude | AgentBrand::Codex => matched.is_some(),
        };
        let mcp_configured = inputs.mcp_configured.is_configured(&brand.to_core());
        let version = matched.and_then(|f| f.version.clone());
        let is_selected = !is_off && custom_command.is_none() && selected_brand == Some(brand);
        let is_active_brand = !is_off && brand == active_brand;

        let core_state = agent_status::brand_connection_state(
            brand.to_core(),
            inputs.live_sessions,
            installed,
            mcp_configured,
        );

        let state = if is_off {
            AgentBadgeState::Disconnected
        } else if matches!(
            core_state,
            AgentConnectionState::ConnectedLive {
                working_now: true,
                ..
            }
        ) || (is_active_brand && (inputs.in_app_working || inputs.recent_trail_active))
        {
            AgentBadgeState::Working
        } else if matches!(
            core_state,
            AgentConnectionState::ConnectedLive {
                working_now: false,
                ..
            }
        ) || (is_active_brand && inputs.trail_connected_recently)
        {
            AgentBadgeState::Connected
        } else if matches!(core_state, AgentConnectionState::Ready { .. }) {
            AgentBadgeState::Ready
        } else {
            AgentBadgeState::Disconnected
        };

        rows.push(AgentOverviewRow {
            brand,
            state,
            installed,
            mcp_configured,
            is_selected,
            version,
            can_run_in_app: brand.can_run_in_app(),
        });
    }

    let active_row_state = rows
        .iter()
        .find(|row| row.brand == active_brand)
        .map(|row| row.state)
        .unwrap_or(AgentBadgeState::Disconnected);

    let active_state = if is_off {
        AgentBadgeState::Disconnected
    } else if active_row_state == AgentBadgeState::Working
        || inputs.in_app_working
        || inputs.recent_trail_active
    {
        AgentBadgeState::Working
    } else if active_row_state == AgentBadgeState::Connected || inputs.trail_connected_recently {
        AgentBadgeState::Connected
    } else if custom_command.is_some() || active_row_state == AgentBadgeState::Ready {
        AgentBadgeState::Ready
    } else {
        AgentBadgeState::Disconnected
    };

    AgentSnapshot {
        active_brand,
        active_state,
        custom_command,
        is_off,
        rows,
    }
}

/// Cache key for pre-baked agent sprites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BankKey {
    brand: AgentBrand,
    mode: ThemeMode,
    muted_tint: u32,
}

#[derive(Clone)]
struct BakedLogoPair {
    colored_shine: Arc<RenderImage>,
    disconnected: Arc<RenderImage>,
}

/// Lazily baked GPU sprite bank for all agent brand logos.
#[derive(Default)]
pub struct AgentLogoBank {
    entries: HashMap<BankKey, BakedLogoPair>,
}

impl Global for AgentLogoBank {}

impl AgentLogoBank {
    fn get_or_bake(
        &mut self,
        brand: AgentBrand,
        mode: ThemeMode,
        muted_tint: u32,
        window: &mut Window,
    ) -> BakedLogoPair {
        let key = BankKey {
            brand,
            mode,
            muted_tint,
        };
        if let Some(pair) = self.entries.get(&key) {
            return pair.clone();
        }
        // Evict stale theme entries for this brand so theme switching does not
        // accumulate orphaned GPU textures.
        let stale_keys: Vec<BankKey> = self
            .entries
            .keys()
            .copied()
            .filter(|existing| existing.brand == brand && *existing != key)
            .collect();
        for stale in stale_keys {
            if let Some(old) = self.entries.remove(&stale) {
                let _ = window.drop_image(old.colored_shine);
                let _ = window.drop_image(old.disconnected);
            }
        }
        let pair = bake_logo_pair(brand, mode, muted_tint);
        self.entries.insert(key, pair.clone());
        pair
    }
}

/// Renders a static brand logo (pristine colored frame 0 or etched monochrome
/// mask when `Disconnected`), suitable for Settings rows and `reduce_motion`.
pub fn render_agent_logo_static(
    brand: AgentBrand,
    state: AgentBadgeState,
    theme: &ThemeTokens,
    size_px: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let pair = lookup_pair(brand, theme.mode, theme.text_muted, window, cx);
    let image = if state.is_colored() {
        pair.colored_shine
    } else {
        pair.disconnected
    };
    paint_logo_frame(image, 0, size_px)
}

/// Renders the active top-bar agent logo with 3-tier metallic shine cadence:
/// - `Disconnected`: static etched monochrome mask.
/// - `reduce_motion`: static colored frame 0 (zero animations).
/// - `Working`: continuous `1.1s` sweep (stops immediately when work ends).
/// - `Connected` / `Ready` with `shine_gen > 0`: one-shot `850ms` metallic
///   glint keyed by `shine_gen` (0 FPS during rest).
pub fn render_agent_logo_animated(
    brand: AgentBrand,
    state: AgentBadgeState,
    shine_gen: u64,
    theme: &ThemeTokens,
    size_px: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let pair = lookup_pair(brand, theme.mode, theme.text_muted, window, cx);
    if !state.is_colored() {
        return paint_logo_frame(pair.disconnected, 0, size_px);
    }

    let reduce_motion = platform::reduce_motion_enabled();
    if reduce_motion || !window.is_window_active() {
        return paint_logo_frame(pair.colored_shine, 0, size_px);
    }

    let image = pair.colored_shine;
    match state {
        AgentBadgeState::Working => div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .with_animation(
                SharedString::from(format!("agent-logo-working-{}", brand.id())),
                Animation::new(Duration::from_millis(SHINE_WORKING_MS)).repeat(),
                move |el, delta| {
                    let frame = shine_frame_index(delta);
                    el.child(paint_logo_frame(image.clone(), frame, size_px))
                },
            )
            .into_any_element(),
        AgentBadgeState::Connected | AgentBadgeState::Ready if shine_gen > 0 => div()
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .with_animation(
                SharedString::from(format!("agent-logo-shine-{}-{shine_gen}", brand.id())),
                Animation::new(Duration::from_millis(SHINE_ONE_SHOT_MS)),
                move |el, delta| {
                    let frame = shine_frame_index(delta);
                    el.child(paint_logo_frame(image.clone(), frame, size_px))
                },
            )
            .into_any_element(),
        AgentBadgeState::Connected | AgentBadgeState::Ready | AgentBadgeState::Disconnected => {
            paint_logo_frame(image, 0, size_px)
        }
    }
}

fn lookup_pair(
    brand: AgentBrand,
    mode: ThemeMode,
    muted_tint: u32,
    window: &mut Window,
    cx: &mut App,
) -> BakedLogoPair {
    cx.default_global::<AgentLogoBank>()
        .get_or_bake(brand, mode, muted_tint, window)
}

fn paint_logo_frame(image: Arc<RenderImage>, frame_idx: usize, size_px: f32) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let _ = window.paint_image(
                bounds,
                Corners::all(px(0.0)),
                image.clone(),
                frame_idx,
                false,
            );
        },
    )
    .w(px(size_px))
    .h(px(size_px))
    .flex_shrink_0()
    .into_any_element()
}

/// Maps animation progress `delta` in `0.0..=1.0` to sprite frame `0..36`.
/// Endpoints (`<= 0.0` and `>= 1.0`) rest cleanly on frame `0` (pristine mark).
pub fn shine_frame_index(delta: f32) -> usize {
    if delta <= 0.0 || delta >= 1.0 {
        return 0;
    }
    let idx = (delta * (SHINE_FRAME_COUNT - 1) as f32).round() as usize;
    idx.clamp(1, SHINE_FRAME_COUNT - 1)
}

/// Decodes and resizes the embedded `96×96` PNG for `brand` to `48×48` RGBA8.
fn decode_base_rgba(brand: AgentBrand) -> RgbaImage {
    let decoded = image::load_from_memory_with_format(brand.png_bytes(), image::ImageFormat::Png)
        .expect("embedded agent logo PNG must decode")
        .to_rgba8();
    let mut resized =
        image::imageops::resize(&decoded, BAKED_SIZE, BAKED_SIZE, FilterType::Lanczos3);
    // Clean any tiny lanczos sub-threshold alpha ringing so background pixels
    // stay strictly transparent (`alpha == 0`).
    for px in resized.pixels_mut() {
        if px[3] <= 2 {
            *px = Rgba([0, 0, 0, 0]);
        }
    }
    resized
}

/// Applies brand-specific base color normalization (Codex Dark/Light re-tint).
fn normalize_base_frame(base: &RgbaImage, brand: AgentBrand, mode: ThemeMode) -> RgbaImage {
    let mut out = base.clone();
    if brand == AgentBrand::Codex {
        let (tr, tg, tb) = match mode {
            ThemeMode::Dark => (0xF0u8, 0xF0u8, 0xF2u8),
            ThemeMode::Light => (0x18u8, 0x18u8, 0x1Bu8),
        };
        for px in out.pixels_mut() {
            if px[3] > 0 {
                px[0] = tr;
                px[1] = tg;
                px[2] = tb;
            } else {
                *px = Rgba([0, 0, 0, 0]);
            }
        }
    } else {
        for px in out.pixels_mut() {
            if px[3] == 0 {
                *px = Rgba([0, 0, 0, 0]);
            }
        }
    }
    out
}

/// Bakes all 36 RGBA8 frames (frame 0 = pristine, frames 1..=35 = diagonal
/// `32°` metallic specular highlight strictly clipped to `alpha > 0`).
fn bake_colored_shine_rgba_frames(brand: AgentBrand, mode: ThemeMode) -> Vec<RgbaImage> {
    let raw = decode_base_rgba(brand);
    let base = normalize_base_frame(&raw, brand, mode);
    let mut frames = Vec::with_capacity(SHINE_FRAME_COUNT);
    frames.push(base.clone());

    let angle = 32.0_f32.to_radians();
    let cos_a = angle.cos();
    let sin_a = angle.sin();
    let inv_size = 1.0 / (BAKED_SIZE as f32);

    let sweep_frames = SHINE_FRAME_COUNT - 1;
    for step in 1..=sweep_frames {
        let t = (step - 1) as f32 / (sweep_frames - 1) as f32;
        // Smooth ease-in-out sine sweep from well off top-left to well off bottom-right.
        let eased = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
        let center = -0.92 + 1.84 * eased;

        let mut frame = base.clone();
        for y in 0..BAKED_SIZE {
            let v = (y as f32 + 0.5) * inv_size - 0.5;
            for x in 0..BAKED_SIZE {
                let p = frame.get_pixel_mut(x, y);
                let a = p[3];
                // Strictly preserve transparent pixels — zero outer halo/bleed.
                if a == 0 {
                    *p = Rgba([0, 0, 0, 0]);
                    continue;
                }
                let u = (x as f32 + 0.5) * inv_size - 0.5;
                let diag = u * cos_a + v * sin_a;
                let d = diag - center;

                // Sharp Gaussian specular core + soft pearlescent shoulder.
                let core = (-d * d / (2.0 * 0.085 * 0.085)).exp();
                let shoulder = (-((d - 0.095).powi(2)) / (2.0 * 0.17 * 0.17)).exp() * 0.36;

                let r = p[0] as f32 / 255.0;
                let g = p[1] as f32 / 255.0;
                let b = p[2] as f32 / 255.0;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;

                // Dampen glint on Claude's dark eye pixels so the eyes remain sharp.
                let eye_factor = if brand == AgentBrand::Claude && lum < 0.20 {
                    0.12
                } else {
                    1.0
                };

                // Pearlescent highlight tint (slightly cool silver-white core +
                // subtle iridescent shoulder).
                let (sr, sg, sb, strength) = match (brand, mode) {
                    (AgentBrand::Codex, ThemeMode::Dark) => (1.0, 1.0, 1.0, 0.92),
                    (AgentBrand::Codex, ThemeMode::Light) => (0.96, 0.98, 1.0, 0.85),
                    _ => (1.0, 0.99, 0.98, 0.84),
                };

                let glint = ((core * 0.92 + shoulder) * strength * eye_factor).clamp(0.0, 1.0);
                // Screen blend preserves color richness while producing a bright
                // metallic specular sheen.
                let mut out_r = 1.0 - (1.0 - r) * (1.0 - sr * glint);
                let mut out_g = 1.0 - (1.0 - g) * (1.0 - sg * glint);
                let mut out_b = 1.0 - (1.0 - b) * (1.0 - sb * glint);

                // Subtle cool-silver shoulder contrast on bright Dark Codex strokes
                // so the metallic glint reads clearly even on `#F0F0F2`.
                if brand == AgentBrand::Codex && mode == ThemeMode::Dark {
                    let trough = (-((d + 0.13).powi(2)) / (2.0 * 0.09 * 0.09)).exp() * 0.16;
                    out_r = (out_r - trough).clamp(0.0, 1.0);
                    out_g = (out_g - trough * 0.9).clamp(0.0, 1.0);
                    out_b = (out_b - trough * 0.7).clamp(0.0, 1.0);
                }

                // Subtle warm-cool pearlescent shift on the trailing shoulder.
                let pearl = (shoulder * 0.14 * eye_factor).clamp(0.0, 0.2);
                out_r = (out_r + pearl * 0.35).clamp(0.0, 1.0);
                out_g = (out_g + pearl * 0.55).clamp(0.0, 1.0);
                out_b = (out_b + pearl).clamp(0.0, 1.0);

                p[0] = (out_r * 255.0).round() as u8;
                p[1] = (out_g * 255.0).round() as u8;
                p[2] = (out_b * 255.0).round() as u8;
                // Keep exact source edge alpha.
                p[3] = a;
            }
        }
        frames.push(frame);
    }

    frames
}

/// Bakes the 1-frame etched monochrome mask for `Disconnected` state.
fn bake_disconnected_rgba_frame(brand: AgentBrand, muted_tint: u32) -> RgbaImage {
    let raw = decode_base_rgba(brand);
    let tr = ((muted_tint >> 16) & 0xFF) as f32;
    let tg = ((muted_tint >> 8) & 0xFF) as f32;
    let tb = (muted_tint & 0xFF) as f32;

    let mut out = ImageBuffer::new(BAKED_SIZE, BAKED_SIZE);
    for (x, y, px) in raw.enumerate_pixels() {
        let a = px[3];
        if a == 0 {
            out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            continue;
        }
        let lum = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
        let is_claude_eye = brand == AgentBrand::Claude && lum < 0.20;
        let (r, g, b, alpha_scale) = if is_claude_eye {
            (tr * 0.45, tg * 0.45, tb * 0.45, 0.74)
        } else {
            (tr, tg, tb, 0.60)
        };
        out.put_pixel(
            x,
            y,
            Rgba([
                r.round().clamp(0.0, 255.0) as u8,
                g.round().clamp(0.0, 255.0) as u8,
                b.round().clamp(0.0, 255.0) as u8,
                (a as f32 * alpha_scale).round().clamp(0.0, 255.0) as u8,
            ]),
        );
    }
    out
}

/// Converts RGBA8 pixels to straight-alpha BGRA8 as expected by GPUI 0.2.2
/// [`RenderImage`].
fn rgba_to_bgra_frame(rgba: RgbaImage) -> Frame {
    let (w, h) = rgba.dimensions();
    let mut raw = rgba.into_raw();
    for chunk in raw.as_chunks_mut::<4>().0 {
        chunk.swap(0, 2);
    }
    let bgra = ImageBuffer::from_raw(w, h, raw).expect("BGRA buffer size matches RGBA");
    Frame::new(bgra)
}

fn bake_logo_pair(brand: AgentBrand, mode: ThemeMode, muted_tint: u32) -> BakedLogoPair {
    let shine_frames: Vec<Frame> = bake_colored_shine_rgba_frames(brand, mode)
        .into_iter()
        .map(rgba_to_bgra_frame)
        .collect();
    let colored_shine = Arc::new(RenderImage::new(shine_frames));

    let disconnected_frame = rgba_to_bgra_frame(bake_disconnected_rgba_frame(brand, muted_tint));
    let disconnected = Arc::new(RenderImage::new(vec![disconnected_frame]));

    BakedLogoPair {
        colored_shine,
        disconnected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use und_core::agents::{known, Found};

    #[test]
    fn sprite_bank_has_exact_frame_counts() {
        for brand in AgentBrand::ALL {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let pair = bake_logo_pair(brand, mode, 0x8E939E);
                assert_eq!(pair.colored_shine.frame_count(), SHINE_FRAME_COUNT);
                assert_eq!(pair.disconnected.frame_count(), 1);
            }
        }
    }

    #[test]
    fn metallic_shine_strictly_preserves_alpha_with_zero_bleed() {
        for brand in AgentBrand::ALL {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let frames = bake_colored_shine_rgba_frames(brand, mode);
                assert_eq!(frames.len(), SHINE_FRAME_COUNT);
                let base = &frames[0];
                let disconnected = bake_disconnected_rgba_frame(brand, 0x8890A0);

                let mut transparent_count = 0usize;
                let mut opaque_count = 0usize;
                let mut brightened_pixels = 0usize;

                for y in 0..BAKED_SIZE {
                    for x in 0..BAKED_SIZE {
                        let b = base.get_pixel(x, y);
                        if b[3] == 0 {
                            transparent_count += 1;
                            assert_eq!(
                                *disconnected.get_pixel(x, y),
                                Rgba([0, 0, 0, 0]),
                                "disconnected bleed at ({x},{y}) for {brand:?}"
                            );
                            for (idx, frame) in frames.iter().enumerate() {
                                assert_eq!(
                                    *frame.get_pixel(x, y),
                                    Rgba([0, 0, 0, 0]),
                                    "alpha bleed on frame {idx} at ({x},{y}) for {brand:?}"
                                );
                            }
                        } else {
                            opaque_count += 1;
                            for (idx, frame) in frames.iter().enumerate().skip(1) {
                                let p = frame.get_pixel(x, y);
                                assert_eq!(
                                    p[3], b[3],
                                    "alpha altered on frame {idx} at ({x},{y}) for {brand:?}"
                                );
                            }
                            let mid = frames[SHINE_FRAME_COUNT / 2].get_pixel(x, y);
                            if mid[0] > b[0] || mid[1] > b[1] || mid[2] > b[2] {
                                brightened_pixels += 1;
                            }
                        }
                    }
                }

                assert!(
                    transparent_count > 100,
                    "{brand:?} should have transparent margin"
                );
                assert!(opaque_count > 200, "{brand:?} should have opaque pixels");
                assert!(
                    brightened_pixels > 40,
                    "{brand:?} in {mode:?} should show visible specular glint"
                );
            }
        }
    }

    #[test]
    fn codex_retints_for_light_and_dark_visibility() {
        let dark_frames = bake_colored_shine_rgba_frames(AgentBrand::Codex, ThemeMode::Dark);
        let light_frames = bake_colored_shine_rgba_frames(AgentBrand::Codex, ThemeMode::Light);

        let dark_lums: Vec<u8> = dark_frames[0]
            .pixels()
            .filter(|p| p[3] >= 200)
            .map(|p| p[0])
            .collect();
        let light_lums: Vec<u8> = light_frames[0]
            .pixels()
            .filter(|p| p[3] >= 200)
            .map(|p| p[0])
            .collect();

        assert!(!dark_lums.is_empty());
        assert!(!light_lums.is_empty());
        assert!(
            dark_lums.iter().all(|&r| r == 0xF0),
            "Dark Codex strokes should be light #F0F0F2"
        );
        assert!(
            light_lums.iter().all(|&r| r == 0x18),
            "Light Codex strokes should be dark #18181B"
        );
    }

    #[test]
    fn claude_eyes_stay_dark_during_specular_sweep() {
        let frames = bake_colored_shine_rgba_frames(AgentBrand::Claude, ThemeMode::Dark);
        let base = &frames[0];
        let mut eye_pixels = 0usize;
        for y in 0..BAKED_SIZE {
            for x in 0..BAKED_SIZE {
                let p0 = base.get_pixel(x, y);
                if p0[3] >= 220 && p0[0] < 40 && p0[1] < 40 && p0[2] < 40 {
                    eye_pixels += 1;
                    for frame in &frames[1..] {
                        let pf = frame.get_pixel(x, y);
                        assert!(
                            pf[0] < 95 && pf[1] < 95 && pf[2] < 95,
                            "Claude eye pixel ({x},{y}) washed out to {:?}",
                            pf
                        );
                    }
                }
            }
        }
        assert!(eye_pixels >= 8, "expected to find Claude dark eye pixels");
    }

    #[test]
    fn resolve_agent_snapshot_tracks_ready_working_connected_and_off() {
        let claude = Found {
            agent: known("claude").unwrap(),
            path: PathBuf::from("/usr/local/bin/claude"),
            version: Some("1.0.0".to_string()),
        };
        let settings = AppSettings::default();

        let empty = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(&[]),
                ..Default::default()
            },
        );
        assert_eq!(empty.active_state, AgentBadgeState::Disconnected);
        assert_eq!(empty.hover_label(), "not connected");

        let ready = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(std::slice::from_ref(&claude)),
                ..Default::default()
            },
        );
        assert_eq!(ready.active_brand, AgentBrand::Claude);
        assert_eq!(ready.active_state, AgentBadgeState::Ready);
        assert_eq!(ready.hover_label(), "claude code · ready");

        let connected = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(std::slice::from_ref(&claude)),
                trail_connected_recently: true,
                ..Default::default()
            },
        );
        assert_eq!(connected.active_state, AgentBadgeState::Connected);
        assert_eq!(connected.hover_label(), "claude code · connected");

        let working = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(std::slice::from_ref(&claude)),
                in_app_working: true,
                ..Default::default()
            },
        );
        assert_eq!(working.active_state, AgentBadgeState::Working);
        assert_eq!(working.hover_label(), "claude code · working");

        let off_settings = AppSettings {
            agent: AgentChoice::Off,
            ..AppSettings::default()
        };
        let off = resolve_agent_snapshot(
            &off_settings,
            &AgentStatusInputs {
                found: Some(&[claude]),
                in_app_working: true,
                recent_trail_active: true,
                trail_connected_recently: true,
                ..Default::default()
            },
        );
        assert_eq!(off.active_state, AgentBadgeState::Disconnected);
        assert_eq!(off.hover_label(), "not connected");
    }

    #[test]
    fn resolve_agent_snapshot_reflects_live_mcp_sessions_config_and_antigravity() {
        let settings = AppSettings::default();
        let claude = Found {
            agent: known("claude").unwrap(),
            path: PathBuf::from("/usr/local/bin/claude"),
            version: Some("1.0.0".to_string()),
        };

        // Antigravity CLI installed with MCP configured becomes Ready even when
        // neither Claude nor Codex is installed.
        let agy_ready = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(&[]),
                antigravity_installed: true,
                mcp_configured: McpConfigured {
                    claude: false,
                    codex: false,
                    antigravity: true,
                },
                ..Default::default()
            },
        );
        assert_eq!(agy_ready.active_brand, AgentBrand::Antigravity);
        assert_eq!(agy_ready.active_state, AgentBadgeState::Ready);
        let agy_row = agy_ready
            .rows
            .iter()
            .find(|r| r.brand == AgentBrand::Antigravity)
            .unwrap();
        assert!(agy_row.installed);
        assert!(agy_row.mcp_configured);
        assert_eq!(agy_row.state, AgentBadgeState::Ready);

        // Live project-matched Antigravity MCP session takes top-bar precedence
        // over an idle installed Claude CLI and surfaces Connected vs Working.
        let live_connected = LiveMcpSession {
            session: agent_status::McpSession {
                pid: 4242,
                started_ms: 1_000,
                last_seen_ms: 1_000,
                client_name: "antigravity".to_string(),
                project_root: "/tmp/repo".to_string(),
            },
            brand: CoreAgentBrand::Antigravity,
            project_match: true,
            working_now: false,
        };
        let connected = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(std::slice::from_ref(&claude)),
                antigravity_installed: true,
                live_sessions: std::slice::from_ref(&live_connected),
                ..Default::default()
            },
        );
        assert_eq!(connected.active_brand, AgentBrand::Antigravity);
        assert_eq!(connected.active_state, AgentBadgeState::Connected);
        assert_eq!(connected.hover_label(), "antigravity · connected");

        let mut live_working = live_connected;
        live_working.working_now = true;
        let working = resolve_agent_snapshot(
            &settings,
            &AgentStatusInputs {
                found: Some(std::slice::from_ref(&claude)),
                antigravity_installed: true,
                live_sessions: &[live_working],
                ..Default::default()
            },
        );
        assert_eq!(working.active_brand, AgentBrand::Antigravity);
        assert_eq!(working.active_state, AgentBadgeState::Working);
        assert_eq!(working.hover_label(), "antigravity · working");
    }

    #[test]
    fn shine_frame_index_rests_at_zero_on_endpoints() {
        assert_eq!(shine_frame_index(0.0), 0);
        assert_eq!(shine_frame_index(1.0), 0);
        assert_eq!(shine_frame_index(0.5), 18);
        assert!((1..SHINE_FRAME_COUNT).contains(&shine_frame_index(0.01)));
        assert!((1..SHINE_FRAME_COUNT).contains(&shine_frame_index(0.99)));
    }
}
