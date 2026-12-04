//! Multi-section Settings overlay replacing the single stuffed Themes dropdown.
//!
//! Compact rounded two-pane layout (`560px` wide, height sized to content up to
//! `460px` max, `148px` left nav rail with gliding pill highlight) split into
//! 3 lowercase sections: `themes`, `ai & agents`, and `general`. Every control
//! applies immediately with no Save/Cancel footer.

mod agents;
mod general;
mod themes;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, point, px, rgb, rgba, AnimationExt, BorrowAppContext, BoxShadow, ClickEvent,
    ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::anim::{ease_out_anim, lerp, TAB_PILL_MS};
use crate::assets::FONT_UI_FAMILY;
use crate::cli_tool::{self, CliAction, CliToolCenter};
use crate::sound::{self, Loudness, Moment};
use crate::theme::{
    AgentChoice, EditorPreference, SpendRule, ThemeId, ThemeMode, ThemeStore, ThemeTokens,
};
use crate::theme_import;
use crate::updates::center::{self, UpdateCenter};
use crate::updates::Choice;
use crate::views::agent_logo::{
    resolve_agent_snapshot, AgentBadgeState, AgentBrand, AgentSnapshot, AgentStatusInputs,
};
use crate::views::glass::{
    animated_glass_switch, glass_panel, glass_pill_ink, glass_pill_surface, setting_row,
    AnimatedSwitchOption, GlassPillStyle, GlassSurfaceTone, SwitchGlideState, POPOVER_RADIUS,
};
use crate::views::welcome::agent_view;

/// Swatches per row in the Themes section grid.
pub(super) const SWATCHES_PER_ROW: usize = 3;
const SETTINGS_CARD_WIDTH: f32 = 600.0;
const NAV_RAIL_WIDTH: f32 = 140.0;
const NAV_ITEM_HEIGHT: f32 = 32.0;
const NAV_ITEM_GAP: f32 = 4.0;
const NAV_RAIL_TOP_PAD: f32 = 10.0;

/// Sections available in the Settings left navigation rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    Themes,
    Agents,
    General,
}

impl SettingsSection {
    pub const ALL: [Self; 3] = [Self::Themes, Self::Agents, Self::General];

    pub fn label(self) -> &'static str {
        match self {
            Self::Themes => "themes",
            Self::Agents => "ai & agents",
            Self::General => "general",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Themes => "settings-nav-themes",
            Self::Agents => "settings-nav-agents",
            Self::General => "settings-nav-general",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Themes => 0,
            Self::Agents => 1,
            Self::General => 2,
        }
    }

    fn pill_top(self) -> f32 {
        NAV_RAIL_TOP_PAD + self.index() as f32 * (NAV_ITEM_HEIGHT + NAV_ITEM_GAP)
    }
}

/// Floating multi-section Settings overlay (`Themes`, `AI & Agents`, `General`).
pub struct SettingsPopover {
    section: SettingsSection,
    prev_section: SettingsSection,
    section_change_gen: u64,
    pub(super) status_message: Option<(bool, String)>,
    /// Concise 1-line inline setup note inside `ai & agents` when user clicks `Set up`.
    pub(super) agent_note: Option<String>,
    /// Latest snapshot pushed from `ShellWindow` (includes live work/trail state).
    pub(super) live_snapshot: Option<AgentSnapshot>,
    /// The choice the keyboard stands on while arrow/Tab keys are in use.
    pub(super) cursor: Option<Pick>,
    /// Where the mouse was last seen over the panel.
    mouse_at: Option<gpui::Point<gpui::Pixels>>,
    /// Brief "Copied" confirmation on the command line tool's Copy button.
    pub(super) cli_copied: bool,
    /// Per-switch gliding indicator state across all 7 Settings segmented switches.
    pub(super) switch_glides: SwitchGlideState,
}

/// One interactive choice of the Settings overlay. Both mouse clicks and
/// keyboard activation dispatch through [`SettingsPopover::pick`].
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// Left navigation rail section switch.
    Section(SettingsSection),
    /// Light, dark, or follow the system (`None`).
    Mode(Option<ThemeMode>),
    Theme(ThemeId, ThemeMode),
    /// The tile that imports a theme file.
    Import,
    /// `true` is less motion.
    Motion(bool),
    /// Select or show setup for a known coding agent brand.
    AgentBrand(AgentBrand),
    /// Turn off in-app coding agent runs.
    AgentOff,
    /// Re-check installed coding agents without restart.
    AgentRefresh,
    /// When `und` may spend agent tokens.
    Spend(SpendRule),
    /// Open the full-screen agent / custom command screen (`ChooseAgent`).
    Agent,
    /// Off (`None`), or on at a loudness.
    Sound(Option<Loudness>),
    Editor(EditorPreference),
    /// Install the bundled `und` command line tool.
    CliInstall,
    /// Update the `und` command line tool from the bundled copy.
    CliUpdate,
    /// Remove the app-managed `und` command line tool.
    CliRemove,
    /// Copy the terminal command shown in the command line tool section.
    CliCopy,
    /// "Check now" for a newer version.
    CheckNow,
    /// How updates go by themselves: 0 off, 1 ask first, 2 install.
    Auto(u8),
    /// Pre-releases are offered (`true`) or skipped.
    Prereleases(bool),
}

/// A key of the panel, once the window has read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKey {
    /// Tab (`false`) or Shift-Tab (`true`).
    Tab(bool),
    Left,
    Right,
    Up,
    Down,
    /// Enter or Space.
    Pick,
}

impl PanelKey {
    pub fn from_key(key: &str, shift: bool) -> Option<Self> {
        Some(match key {
            "tab" => Self::Tab(shift),
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            "enter" | "space" => Self::Pick,
            _ => return None,
        })
    }
}

impl SettingsPopover {
    pub fn new() -> Self {
        Self::in_section(SettingsSection::Themes)
    }

    pub fn in_section(section: SettingsSection) -> Self {
        Self {
            section,
            prev_section: section,
            section_change_gen: 0,
            status_message: None,
            agent_note: None,
            live_snapshot: None,
            cursor: None,
            mouse_at: None,
            cli_copied: false,
            switch_glides: SwitchGlideState::default(),
        }
    }

    pub fn active_section(&self) -> SettingsSection {
        self.section
    }

    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        if self.section != section {
            self.prev_section = self.section;
            self.section = section;
            self.section_change_gen = self.section_change_gen.wrapping_add(1);
            self.agent_note = None;
            if section == SettingsSection::Agents {
                agent_view::refresh_agents(cx);
            } else if section == SettingsSection::General {
                cli_tool::refresh(cx);
            }
            cx.notify();
        }
    }

    /// Updates the live agent snapshot from `ShellWindow` so the `ai & agents`
    /// section reflects live in-app work and `AgentTrail` activity.
    pub fn sync_agent_snapshot(&mut self, snapshot: AgentSnapshot) {
        self.live_snapshot = Some(snapshot);
    }

    /// Returns the live snapshot pushed from `ShellWindow`, or resolves a
    /// standalone snapshot directly from globals when rendered on its own.
    pub(super) fn snapshot(&self, cx: &Context<Self>) -> AgentSnapshot {
        if let Some(live) = &self.live_snapshot {
            return live.clone();
        }
        let settings = &cx.global::<ThemeStore>().settings;
        let found = agent_view::found_agents(cx);
        let env = agent_view::agent_environment(cx);
        resolve_agent_snapshot(
            settings,
            &AgentStatusInputs {
                found,
                antigravity_installed: env.antigravity_installed,
                mcp_configured: env.mcp_configured,
                live_sessions: &env.live_sessions,
                ..Default::default()
            },
        )
    }

    /// Every keyboard-navigable choice in the active section, row by row,
    /// starting with the 3 section navigation items.
    fn rows(&self, cx: &Context<Self>) -> Vec<Vec<Pick>> {
        let mut rows = vec![vec![
            Pick::Section(SettingsSection::Themes),
            Pick::Section(SettingsSection::Agents),
            Pick::Section(SettingsSection::General),
        ]];

        match self.section {
            SettingsSection::Themes => {
                let settings = &cx.global::<ThemeStore>().settings;
                rows.push(vec![
                    Pick::Mode(Some(ThemeMode::Light)),
                    Pick::Mode(Some(ThemeMode::Dark)),
                    Pick::Mode(None),
                ]);
                let mut tiles: Vec<Pick> = ThemeId::builtin_light()
                    .iter()
                    .chain(ThemeId::builtin_dark().iter())
                    .filter_map(ThemeTokens::builtin)
                    .map(|tokens| Pick::Theme(tokens.id, tokens.mode))
                    .chain(
                        settings
                            .imported_themes
                            .iter()
                            .map(|tokens| Pick::Theme(tokens.id.clone(), tokens.mode)),
                    )
                    .collect();
                tiles.push(Pick::Import);
                rows.extend(tiles.chunks(SWATCHES_PER_ROW).map(<[Pick]>::to_vec));
                rows.push(vec![Pick::Motion(false), Pick::Motion(true)]);
            }
            SettingsSection::Agents => {
                rows.push(vec![Pick::AgentRefresh]);
                for brand in AgentBrand::ALL {
                    rows.push(vec![Pick::AgentBrand(brand)]);
                }
                rows.push(vec![
                    Pick::Spend(SpendRule::AskOncePerProject),
                    Pick::Spend(SpendRule::AskEveryTime),
                    Pick::Spend(SpendRule::GoAhead),
                ]);
                rows.push(vec![Pick::Agent, Pick::AgentOff]);
            }
            SettingsSection::General => {
                rows.push(
                    std::iter::once(None)
                        .chain(Loudness::ALL.map(Some))
                        .map(Pick::Sound)
                        .collect(),
                );
                rows.push(
                    EditorPreference::ALL
                        .into_iter()
                        .map(Pick::Editor)
                        .collect(),
                );
                if let Some(cli) = cx.try_global::<CliToolCenter>() {
                    if let Some((_, _, action)) = cli.primary_action() {
                        rows.push(vec![Self::cli_pick(action)]);
                    }
                    if cli.command_hint().is_some() {
                        rows.push(vec![Pick::CliCopy]);
                    }
                }
                if let Some(center) = cx.try_global::<UpdateCenter>() {
                    rows.push(vec![Pick::CheckNow]);
                    let modes = if center.installs_by_itself() { 3 } else { 2 };
                    rows.push((0..modes).map(Pick::Auto).collect());
                    rows.push(vec![Pick::Prereleases(false), Pick::Prereleases(true)]);
                }
            }
        }

        rows
    }

    /// A key moves the keyboard's place, or picks what it stands on.
    /// Left, Right and Tab walk through the choices one by one, Up and
    /// Down go to the row above or below.
    pub fn key(&mut self, key: PanelKey, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let flat: Vec<Pick> = rows.iter().flatten().cloned().collect();
        if flat.is_empty() {
            return;
        }
        let here = self
            .cursor
            .as_ref()
            .and_then(|cursor| flat.iter().position(|pick| pick == cursor));
        let next = |from: Option<usize>, step: isize| -> usize {
            match from {
                None if step < 0 => flat.len() - 1,
                None => 0,
                Some(at) => (at as isize + step).rem_euclid(flat.len() as isize) as usize,
            }
        };
        let target = match key {
            PanelKey::Pick => {
                if let Some(pick) = self.cursor.clone() {
                    self.pick(pick, window, cx);
                }
                return;
            }
            PanelKey::Tab(back) => next(here, if back { -1 } else { 1 }),
            PanelKey::Left => next(here, -1),
            PanelKey::Right => next(here, 1),
            PanelKey::Up | PanelKey::Down => {
                let Some(at) = here else {
                    self.cursor = flat.first().cloned();
                    sound::play(Moment::Select);
                    cx.notify();
                    return;
                };
                let (row, column) = rows
                    .iter()
                    .enumerate()
                    .find_map(|(row, picks)| {
                        picks
                            .iter()
                            .position(|pick| *pick == flat[at])
                            .map(|column| (row, column))
                    })
                    .unwrap_or((0, 0));
                let other = (row as isize + if key == PanelKey::Down { 1 } else { -1 })
                    .rem_euclid(rows.len() as isize) as usize;
                let column = column.min(rows[other].len() - 1);
                flat.iter()
                    .position(|pick| *pick == rows[other][column])
                    .unwrap_or(0)
            }
        };
        self.cursor = Some(flat[target].clone());
        sound::play(Moment::Select);
        cx.notify();
    }

    /// What a click on a choice, or Enter on it, does.
    pub fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Section(section) => {
                sound::play(Moment::Select);
                self.set_section(section, cx);
            }
            Pick::Mode(None) => self.follow_system(cx),
            Pick::Mode(Some(mode)) => {
                let id = {
                    let settings = &cx.global::<ThemeStore>().settings;
                    match mode {
                        ThemeMode::Light => settings.light_theme.clone(),
                        ThemeMode::Dark => settings.dark_theme.clone(),
                    }
                };
                self.select_theme(id, mode, cx);
            }
            Pick::Theme(id, mode) => self.select_theme(id, mode, cx),
            Pick::Import => self.prompt_import_theme(cx),
            Pick::Motion(less) => {
                if crate::platform::system_reduce_motion() && !less {
                    return;
                }
                sound::play(Moment::Select);
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.set_less_motion(less);
                });
                cx.refresh_windows();
                cx.notify();
            }
            Pick::AgentBrand(brand) => self.pick_agent_brand(brand, cx),
            Pick::AgentOff => {
                sound::play(Moment::Select);
                self.agent_note = None;
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.set_agent(AgentChoice::Off);
                });
                self.live_snapshot = None;
                cx.refresh_windows();
                cx.notify();
            }
            Pick::AgentRefresh => {
                sound::play(Moment::Select);
                self.agent_note = None;
                agent_view::refresh_agents(cx);
                cx.notify();
            }
            Pick::Spend(rule) => {
                if matches!(cx.global::<ThemeStore>().settings.agent, AgentChoice::Off) {
                    sound::play(Moment::Cannot);
                    return;
                }
                sound::play(Moment::Select);
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.set_spend(rule);
                });
                cx.refresh_windows();
                cx.notify();
            }
            Pick::Agent => window.dispatch_action(Box::new(crate::ChooseAgent), cx),
            Pick::Sound(choice) => {
                cx.update_global::<ThemeStore, _>(|store, _| {
                    let loudness = choice.unwrap_or(store.settings.sound_loudness);
                    store.set_sounds(choice.is_some(), loudness);
                });
                sound::play(Moment::Select);
                cx.notify();
            }
            Pick::Editor(pref) => self.select_editor(pref, cx),
            Pick::CliInstall => self.trigger_cli_action(CliAction::Install, cx),
            Pick::CliUpdate => self.trigger_cli_action(CliAction::Update, cx),
            Pick::CliRemove => self.trigger_cli_action(CliAction::Remove, cx),
            Pick::CliCopy => {
                let command = cx
                    .try_global::<CliToolCenter>()
                    .and_then(CliToolCenter::command_hint)
                    .map(|(_, cmd)| cmd.to_string());
                if let Some(cmd) = command {
                    sound::play(Moment::Select);
                    cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                    self.cli_copied = true;
                    cx.notify();
                }
            }
            Pick::CheckNow => {
                if !cx
                    .try_global::<UpdateCenter>()
                    .is_some_and(UpdateCenter::working)
                {
                    sound::play(Moment::Select);
                    center::check(cx, true);
                    cx.notify();
                }
            }
            Pick::Auto(mode) => {
                sound::play(Moment::Select);
                let (check, install) = match mode {
                    0 => (false, false),
                    1 => (true, false),
                    _ => (true, true),
                };
                center::choose(cx, Choice::AutoCheck(check));
                center::choose(cx, Choice::AutoInstall(install));
                cx.notify();
            }
            Pick::Prereleases(on) => {
                sound::play(Moment::Select);
                center::choose(cx, Choice::Prereleases(on));
                cx.notify();
            }
        }
    }

    fn pick_agent_brand(&mut self, brand: AgentBrand, cx: &mut Context<Self>) {
        let snapshot = self.snapshot(cx);
        let row = snapshot.rows.iter().find(|r| r.brand == brand);
        let installed = row.is_some_and(|r| r.installed);

        if brand.can_run_in_app() && installed {
            sound::play(Moment::Select);
            self.agent_note = None;
            cx.update_global::<ThemeStore, _>(|store, _| {
                store.set_agent(AgentChoice::Known(brand.id().to_string()));
            });
            self.live_snapshot = None;
            cx.refresh_windows();
            cx.notify();
            return;
        }

        sound::play(Moment::Press);
        let mcp_configured = row.is_some_and(|r| r.mcp_configured);
        let live_connected = row.is_some_and(|r| {
            matches!(
                r.state,
                AgentBadgeState::Connected | AgentBadgeState::Working
            )
        });
        self.agent_note = Some(match brand {
            AgentBrand::Claude => {
                "install Claude Code and run `und mcp`, then click Check again".to_string()
            }
            AgentBrand::Codex => {
                "install Codex CLI and add `und mcp` in ~/.codex/config.toml, then Check again"
                    .to_string()
            }
            AgentBrand::Antigravity if live_connected => {
                "Antigravity is connected to und over MCP right now".to_string()
            }
            AgentBrand::Antigravity if mcp_configured => {
                "Antigravity has und MCP configured — open it in this project to connect"
                    .to_string()
            }
            AgentBrand::Antigravity => {
                "connect Antigravity via MCP (`und mcp` in ~/.gemini/antigravity/mcp_config.json)"
                    .to_string()
            }
        });
        cx.notify();
    }

    pub(super) fn cli_pick(action: CliAction) -> Pick {
        match action {
            CliAction::Install => Pick::CliInstall,
            CliAction::Update => Pick::CliUpdate,
            CliAction::Remove => Pick::CliRemove,
        }
    }

    fn trigger_cli_action(&mut self, action: CliAction, cx: &mut Context<Self>) {
        if !cx
            .try_global::<CliToolCenter>()
            .is_some_and(CliToolCenter::working)
        {
            sound::play(Moment::Select);
            self.cli_copied = false;
            cli_tool::run_action(cx, action);
            cx.notify();
        }
    }

    /// The choice the keyboard stands on, if the keys are in use.
    #[cfg(test)]
    pub fn cursor(&self) -> Option<&Pick> {
        self.cursor.as_ref()
    }

    /// The keyboard leaves the panel when it closes.
    pub fn forget_cursor(&mut self) {
        self.cursor = None;
        self.cli_copied = false;
        self.agent_note = None;
    }

    /// The focus ring around the choice the keyboard stands on.
    pub(super) fn ring(&self, pick: &Pick, theme: &ThemeTokens) -> Vec<BoxShadow> {
        if self.cursor.as_ref() != Some(pick) {
            return Vec::new();
        }
        vec![BoxShadow {
            color: theme.active_ring_color().into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
        }]
    }

    fn select_theme(&mut self, id: ThemeId, mode: ThemeMode, cx: &mut Context<Self>) {
        sound::play(Moment::Select);
        self.status_message = None;
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.select_theme(id, mode);
        });
        cx.refresh_windows();
        cx.notify();
    }

    fn follow_system(&mut self, cx: &mut Context<Self>) {
        sound::play(Moment::Select);
        self.status_message = None;
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.follow_system_appearance();
        });
        cx.refresh_windows();
        cx.notify();
    }

    fn select_editor(&mut self, pref: EditorPreference, cx: &mut Context<Self>) {
        sound::play(Moment::Select);
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.set_editor(pref);
        });
        cx.refresh_windows();
        cx.notify();
    }

    fn prompt_import_theme(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("choose a Ghostty, Zed or iTerm theme file".into()),
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let result = theme_import::import_theme_file(&path);
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(theme) => {
                        let imported_name = theme.name.clone();
                        cx.update_global::<ThemeStore, _>(|store, _| {
                            store.import_theme(theme);
                        });
                        view.status_message = Some((false, format!("now using {imported_name}")));
                        cx.refresh_windows();
                    }
                    Err(err) => {
                        view.status_message =
                            Some((true, format!("couldn't import this theme. {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reusable animated Liquid Glass segmented switch synced with this popover's glide state.
    pub(super) fn animated_switch(
        &mut self,
        track_debug_name: &'static str,
        options: Vec<AnimatedSwitchOption>,
        selected: Option<usize>,
        pad_x: f32,
        theme: &ThemeTokens,
        window: &Window,
    ) -> gpui::Div {
        let (prev_selected, change_gen) = self.switch_glides.sync(track_debug_name, selected);
        animated_glass_switch(
            track_debug_name,
            options,
            selected,
            prev_selected,
            change_gen,
            pad_x,
            theme.popover_bg,
            theme,
            window,
        )
    }

    /// Single-line hairline row: lowercase label on the left, animated Liquid Glass switch on the right.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn animated_switch_row(
        &mut self,
        debug_name: &'static str,
        track_debug_name: &'static str,
        label: String,
        options: Vec<AnimatedSwitchOption>,
        selected: Option<usize>,
        theme: &ThemeTokens,
        window: &Window,
    ) -> gpui::Div {
        let control =
            self.animated_switch(track_debug_name, options, selected, 10.0, theme, window);
        setting_row(debug_name, label, control, theme)
    }

    fn render_nav_rail(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> gpui::Div {
        let from_y = self.prev_section.pill_top();
        let to_y = self.section.pill_top();
        let pill_anim_id =
            SharedString::from(format!("settings-nav-pill-{}", self.section_change_gen));

        let gliding_pill = div()
            .debug_selector(|| "settings-nav-indicator".to_string())
            .absolute()
            .left(px(10.0))
            .right(px(10.0))
            .top(px(to_y))
            .h(px(NAV_ITEM_HEIGHT))
            .overflow_hidden()
            .rounded_full()
            .child(glass_pill_surface(
                theme.popover_bg,
                GlassPillStyle::Chosen,
                theme,
                false,
            ))
            .with_animation(pill_anim_id, ease_out_anim(TAB_PILL_MS), move |el, t| {
                el.top(px(lerp(from_y, to_y, t)))
            });

        let active_nav_ink = glass_pill_ink(theme.popover_bg, GlassPillStyle::Chosen, theme);
        let nav_items = SettingsSection::ALL.into_iter().map(|section| {
            let selected = section == self.section;
            let id_str = section.id();
            div()
                .id(SharedString::from(id_str))
                .debug_selector(move || id_str.to_string())
                .w_full()
                .h(px(NAV_ITEM_HEIGHT))
                .px(px(12.0))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(if selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if selected {
                    active_nav_ink
                } else {
                    rgb(theme.text_secondary).into()
                })
                .when(!selected, |el| {
                    el.hover(|s| {
                        s.bg(rgba(theme.control_hover_bg))
                            .text_color(rgb(theme.text_primary))
                    })
                })
                .active(|s| s.opacity(0.86))
                .shadow(self.ring(&Pick::Section(section), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Section(section), window, cx);
                }))
                .child(section.label())
        });

        div()
            .relative()
            .w(px(NAV_RAIL_WIDTH))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgba(theme.border_subtle))
            .p(px(NAV_RAIL_TOP_PAD))
            .flex()
            .flex_col()
            .child(gliding_pill)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(NAV_ITEM_GAP))
                    .children(nav_items),
            )
    }
}

impl Default for SettingsPopover {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for SettingsPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_cap = (window.viewport_size().height - px(68.0)).max(px(240.0));
        let max_height = viewport_cap.min(px(500.0));
        let theme = cx.global::<ThemeStore>().active.clone();

        let content = match self.section {
            SettingsSection::Themes => themes::render_themes_section(self, &theme, window, cx),
            SettingsSection::Agents => agents::render_agents_section(self, &theme, window, cx),
            SettingsSection::General => general::render_general_section(self, &theme, window, cx),
        };

        glass_panel(
            &theme,
            theme.popover_bg,
            POPOVER_RADIUS,
            GlassSurfaceTone::Popover,
        )
        .id("themes-popover-card")
        .debug_selector(|| "settings-card".to_string())
        .w(px(SETTINGS_CARD_WIDTH))
        .max_h(max_height)
        .flex()
        .flex_row()
        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
            let moved = this.mouse_at.is_none_or(|at| {
                (f32::from(at.x) - f32::from(event.position.x)).abs() > 1.0
                    || (f32::from(at.y) - f32::from(event.position.y)).abs() > 1.0
            });
            this.mouse_at = Some(event.position);
            if moved && this.cursor.is_some() {
                this.cursor = None;
                cx.notify();
            }
        }))
        // Consume clicks and scroll wheel inside the popover so backdrop/canvas never receive them.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll_wheel(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(self.render_nav_rail(&theme, cx))
        .child(
            div()
                .id("settings-content-scroll")
                .debug_selector(|| "settings-content-scroll".to_string())
                .flex_1()
                .min_w_0()
                .max_h(max_height)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .child(div().w_full().pb(px(10.0)).flex().flex_col().child(content)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::center::Phase;

    #[test]
    fn updates_status_uses_plain_sentences_without_label_comma() {
        for phase in [
            Phase::Idle,
            Phase::Checking,
            Phase::UpToDate,
            Phase::Installing("0.9.0".to_string()),
            Phase::Command("0.9.0".to_string(), "sudo apt upgrade und".to_string()),
            Phase::Failed("could not reach github".to_string()),
        ] {
            let line = general::updates_status_sentence(&phase, "0.8.0");
            assert!(
                !line.starts_with("updates,"),
                "unexpected label-comma prefix in {line:?}"
            );
            assert!(
                line.chars().next().is_some_and(char::is_lowercase),
                "expected lowercase sentence outside button: {line:?}"
            );
        }
        assert_eq!(
            general::updates_status_sentence(&Phase::UpToDate, "0.8.0"),
            "you have the newest version"
        );
    }

    #[gpui::test]
    fn settings_popover_rows_align_without_clipping_in_dark_and_light(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::theme::AppSettings;
        use crate::updates::center::UpdateCenter;

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|app| {
                let settings = AppSettings {
                    mode_override: Some(mode),
                    ..Default::default()
                };
                app.set_global(ThemeStore::new(settings, mode, true));
                app.set_global(UpdateCenter::real());
                app.set_global(CliToolCenter::real());
            });

            let (popover, wcx) = cx.add_window_view(|_, _| SettingsPopover::new());
            wcx.refresh().unwrap();

            // 1. Themes tab: motion row & switch track breathing room inside card.
            let card = wcx
                .debug_bounds("settings-card")
                .expect("settings-card bounds");
            let motion_row = wcx
                .debug_bounds("settings-row-motion")
                .expect("settings-row-motion bounds");
            let motion_track = wcx
                .debug_bounds("settings-switch-track-motion")
                .expect("settings-switch-track-motion bounds");
            assert!(
                f32::from(motion_row.right()) <= f32::from(card.right()) + 0.5,
                "motion row overflows settings-card right edge"
            );
            assert!(
                f32::from(motion_row.size.height) >= 48.0,
                "motion row height too small: {:?}",
                motion_row.size.height
            );
            assert!(
                f32::from(motion_track.origin.y - motion_row.origin.y) >= 6.0,
                "motion track too close to top divider"
            );
            assert!(
                f32::from(motion_row.bottom() - motion_track.bottom()) >= 6.0,
                "motion track too close to bottom edge"
            );

            // 2. General tab: equal row heights, shared left edge, stacked editor row with zero right clipping.
            popover.update(wcx, |this, cx| {
                this.set_section(SettingsSection::General, cx);
            });
            wcx.refresh().unwrap();

            let card = wcx
                .debug_bounds("settings-card")
                .expect("settings-card bounds on general");
            let sounds_row = wcx
                .debug_bounds("settings-row-sounds")
                .expect("settings-row-sounds");
            let editor_row = wcx
                .debug_bounds("settings-row-editor")
                .expect("settings-row-editor");
            let last_editor_pill = wcx
                .debug_bounds("settings-editor-last-pill")
                .expect("settings-editor-last-pill");
            let updates_row = wcx
                .debug_bounds("settings-row-updates")
                .expect("settings-row-updates");
            let auto_row = wcx
                .debug_bounds("settings-row-auto-updates")
                .expect("settings-row-auto-updates");
            let pre_row = wcx
                .debug_bounds("settings-row-prereleases")
                .expect("settings-row-prereleases");
            let sounds_track = wcx
                .debug_bounds("settings-switch-track-sounds")
                .expect("settings-switch-track-sounds");

            // Shared left edge across all rows.
            for (name, row) in [
                ("editor", editor_row),
                ("updates", updates_row),
                ("auto", auto_row),
                ("pre", pre_row),
            ] {
                assert!(
                    (f32::from(row.origin.x) - f32::from(sounds_row.origin.x)).abs() <= 0.5,
                    "{name} row left edge mismatch: {:?} vs {:?}",
                    row.origin.x,
                    sounds_row.origin.x
                );
            }
            // Equal heights for single-line switch rows (>= 48px, delta <= 1px).
            for (name, row) in [("auto", auto_row), ("pre", pre_row)] {
                let h = f32::from(row.size.height);
                assert!(h >= 48.0, "{name} row compressed below 48px: {h}");
                assert!(
                    (h - f32::from(sounds_row.size.height)).abs() <= 1.0,
                    "{name} row height {h} != sounds row height {:?}",
                    sounds_row.size.height
                );
            }
            // Breathing room between sounds pill switch and dividers.
            assert!(f32::from(sounds_track.origin.y - sounds_row.origin.y) >= 6.0);
            assert!(f32::from(sounds_row.bottom() - sounds_track.bottom()) >= 6.0);
            // Rightmost editor pill fits strictly inside the card with zero right-edge clipping.
            assert!(
                f32::from(last_editor_pill.right()) <= f32::from(card.right()) - 12.0,
                "editor last pill clipped right edge: pill_right={:?} card_right={:?}",
                last_editor_pill.right(),
                card.right()
            );

            // 3. Agents tab: spend & custom command rows share left edge and min height.
            popover.update(wcx, |this, cx| {
                this.set_section(SettingsSection::Agents, cx);
            });
            wcx.refresh().unwrap();

            let spend_row = wcx
                .debug_bounds("settings-row-spend")
                .expect("settings-row-spend");
            let agent_row = wcx
                .debug_bounds("settings-row-agent")
                .expect("settings-row-agent");
            assert!(f32::from(spend_row.size.height) >= 48.0);
            assert!(f32::from(agent_row.size.height) >= 48.0);
            assert!((f32::from(spend_row.origin.x) - f32::from(agent_row.origin.x)).abs() <= 0.5);
        }
    }
}
