//! Interactive choices (`Pick`), keyboard navigation (`PanelKey`, `rows`, `key`),
//! and immediate-apply action dispatch for [`SettingsPopover`].

use gpui::{BorrowAppContext, ClipboardItem, Context, PathPromptOptions, Window};

use crate::cli_tool::{self, CliAction, CliToolCenter};
use crate::sound::{self, Loudness, Moment};
use crate::theme::{
    AgentChoice, EditorPreference, SpendRule, ThemeId, ThemeMode, ThemeStore, ThemeTokens,
};
use crate::theme_import;
use crate::updates::center::{self, Phase, UpdateCenter};
use crate::updates::Choice;
use crate::views::agent_logo::{AgentBadgeState, AgentBrand};
use crate::views::welcome::agent_view;

use super::{SettingsPopover, SettingsSection, SWATCHES_PER_ROW};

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
    /// "Install and restart" when a newer version is available.
    InstallNow,
    /// How updates go by themselves: 0 off, 1 ask first, 2 install.
    Auto(u8),
    /// Pre-releases are offered (`true`) or skipped.
    Prereleases(bool),
    /// Copy the `.deb` terminal update command.
    CopyUpdateCommand,
    /// Expand or collapse a release changelog entry by version string.
    ToggleRelease(String),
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
    /// Every keyboard-navigable choice in the active section, row by row,
    /// starting with the 4 section navigation items.
    fn rows(&self, cx: &Context<Self>) -> Vec<Vec<Pick>> {
        let mut rows = vec![vec![
            Pick::Section(SettingsSection::Themes),
            Pick::Section(SettingsSection::Agents),
            Pick::Section(SettingsSection::General),
            Pick::Section(SettingsSection::Updates),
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
            }
            SettingsSection::Updates => {
                if let Some(center) = cx.try_global::<UpdateCenter>() {
                    if matches!(center.phase, Phase::Available(_)) {
                        rows.push(vec![Pick::InstallNow, Pick::CheckNow]);
                    } else {
                        rows.push(vec![Pick::CheckNow]);
                    }
                    if matches!(center.phase, Phase::Command(_, _)) {
                        rows.push(vec![Pick::CopyUpdateCommand]);
                    }
                    let modes = if center.installs_by_itself() { 3 } else { 2 };
                    rows.push((0..modes).map(Pick::Auto).collect());
                    rows.push(vec![Pick::Prereleases(false), Pick::Prereleases(true)]);
                    let prereleases = cx.global::<ThemeStore>().settings.include_prereleases;
                    for entry in center.changelog(prereleases) {
                        rows.push(vec![Pick::ToggleRelease(entry.version.to_string())]);
                    }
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
                    self.update_cmd_copied = false;
                    center::check(cx, true);
                    cx.notify();
                }
            }
            Pick::InstallNow => {
                if matches!(
                    cx.try_global::<UpdateCenter>().map(|c| &c.phase),
                    Some(Phase::Available(_))
                ) {
                    sound::play(Moment::Select);
                    center::install_now(cx);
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
            Pick::CopyUpdateCommand => {
                let command = cx
                    .try_global::<UpdateCenter>()
                    .and_then(|c| match &c.phase {
                        Phase::Command(_, cmd) => Some(cmd.clone()),
                        _ => None,
                    });
                if let Some(cmd) = command {
                    sound::play(Moment::Select);
                    cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                    self.update_cmd_copied = true;
                    cx.notify();
                }
            }
            Pick::ToggleRelease(version) => {
                sound::play(Moment::Select);
                self.toggle_release_expanded(&version);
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
}
