//! The Themes panel: a Light / Dark / System switch, every theme as a
//! swatch (light ones, dark ones, imported ones, then a tile that imports a
//! Ghostty, Zed or iTerm theme file), and the editor that opens code files.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, hsla, point, px, rgb, rgba, AnyElement, BorrowAppContext, BoxShadow, ClickEvent,
    ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::cli_tool::{self, CliAction, CliToolCenter};
use crate::sound::{self, Loudness, Moment};
use crate::theme::{EditorPreference, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
use crate::theme_import;
use crate::updates::center::{self, Phase, UpdateCenter};
use crate::updates::Choice;

/// Floating popover allowing live built-in theme switching, theme file import,
/// and external editor preference selection.
pub struct ThemesPopover {
    status_message: Option<(bool, String)>,
    /// The choice the keyboard stands on, while the keys are used. It
    /// shows from the first key and goes when the mouse moves.
    cursor: Option<Pick>,
    /// Where the mouse was last seen over the panel.
    mouse_at: Option<gpui::Point<gpui::Pixels>>,
    /// Brief "Copied" confirmation on the command line tool's Copy button.
    cli_copied: bool,
}

/// One choice of the panel. A click and a key do the same thing for it
/// (`ThemesPopover::pick`).
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// Light, dark, or follow the system (`None`).
    Mode(Option<ThemeMode>),
    Theme(ThemeId, ThemeMode),
    /// The tile that imports a theme file.
    Import,
    Editor(EditorPreference),
    /// `true` is less motion.
    Motion(bool),
    /// Off (`None`), or on at a loudness.
    Sound(Option<Loudness>),
    /// "Check now" for a newer version.
    CheckNow,
    /// How updates go by themselves: 0 off, 1 ask first, 2 install.
    Auto(u8),
    /// Pre-releases are offered (`true`) or skipped.
    Prereleases(bool),
    /// Install the bundled `und` command line tool.
    CliInstall,
    /// Update the `und` command line tool from the bundled copy.
    CliUpdate,
    /// Remove the app-managed `und` command line tool.
    CliRemove,
    /// Copy the terminal command shown in the command line tool section.
    CliCopy,
    /// The row that opens the screen of the agent.
    Agent,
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

impl ThemesPopover {
    pub fn new() -> Self {
        Self {
            status_message: None,
            cursor: None,
            mouse_at: None,
            cli_copied: false,
        }
    }

    /// Every choice, row by row, in the order the panel draws them.
    fn rows(cx: &Context<Self>) -> Vec<Vec<Pick>> {
        let settings = &cx.global::<ThemeStore>().settings;
        let mut rows = vec![vec![
            Pick::Mode(Some(ThemeMode::Light)),
            Pick::Mode(Some(ThemeMode::Dark)),
            Pick::Mode(None),
        ]];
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
        if let Some(center) = cx.try_global::<UpdateCenter>() {
            rows.push(vec![Pick::CheckNow]);
            let modes = if center.installs_by_itself() { 3 } else { 2 };
            rows.push((0..modes).map(Pick::Auto).collect());
            rows.push(vec![Pick::Prereleases(false), Pick::Prereleases(true)]);
        }
        if let Some(cli) = cx.try_global::<CliToolCenter>() {
            if let Some((_, _, action)) = cli.primary_action() {
                rows.push(vec![Self::cli_pick(action)]);
            }
            if cli.command_hint().is_some() {
                rows.push(vec![Pick::CliCopy]);
            }
        }
        rows.push(vec![Pick::Agent]);
        rows
    }

    /// A key moves the keyboard's place, or picks what it stands on.
    /// Left, Right and Tab walk through the choices one by one, Up and
    /// Down go to the row above or below.
    pub fn key(&mut self, key: PanelKey, window: &mut Window, cx: &mut Context<Self>) {
        let rows = Self::rows(cx);
        let flat: Vec<Pick> = rows.iter().flatten().cloned().collect();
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
            Pick::Editor(pref) => self.select_editor(pref, cx),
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
            Pick::Sound(choice) => {
                cx.update_global::<ThemeStore, _>(|store, _| {
                    let loudness = choice.unwrap_or(store.settings.sound_loudness);
                    store.set_sounds(choice.is_some(), loudness);
                });
                sound::play(Moment::Select);
                cx.notify();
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
            Pick::Agent => window.dispatch_action(Box::new(crate::ChooseAgent), cx),
        }
    }

    fn cli_pick(action: CliAction) -> Pick {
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
    }

    /// The ring around the choice the keyboard stands on.
    fn ring(&self, pick: &Pick, theme: &ThemeTokens) -> Vec<BoxShadow> {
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

    fn render_swatch(
        &self,
        swatch: &ThemeTokens,
        is_active: bool,
        active_theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let swatch_id = swatch.id.clone();
        let swatch_mode = swatch.mode;
        let card_element_id = SharedString::from(format!("theme-swatch-{}", swatch.name));
        let keyed = self.cursor == Some(Pick::Theme(swatch.id.clone(), swatch.mode));
        let ring_color = if is_active || keyed {
            active_theme.active_ring_color()
        } else {
            rgba(0x0000_0000)
        };
        let label_color = if is_active {
            rgb(active_theme.text_primary)
        } else {
            rgb(active_theme.text_muted)
        };
        let label_weight = if is_active {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };

        let dots = swatch
            .palette_dots
            .iter()
            .enumerate()
            .map(|(idx, &hex)| {
                let mut dot = div().w(px(15.0)).h(px(15.0)).rounded_full().bg(rgb(hex));
                if idx > 0 {
                    dot = dot.ml(px(-3.0));
                }
                dot
            })
            .collect::<Vec<_>>();

        div()
            .id(card_element_id)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .group(SharedString::from(format!("swatch-{}", swatch.name)))
            .active(|s| s.opacity(0.78))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick(Pick::Theme(swatch_id.clone(), swatch_mode), window, cx);
            }))
            .child(
                // Offset cobalt active ring (2px border + 2px outer gap around the 118x76 card).
                div()
                    .w(px(126.0))
                    .h(px(84.0))
                    .rounded(px(15.0))
                    .border_2()
                    .border_color(ring_color)
                    .when(!is_active, |el| {
                        el.group_hover(format!("swatch-{}", swatch.name), |s| {
                            s.border_color(rgba(active_theme.border_strong))
                        })
                    })
                    .p(px(2.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(118.0))
                            .h(px(76.0))
                            .rounded(px(11.0))
                            .bg(rgb(swatch.swatch_bg))
                            .border_1()
                            .border_color(rgba(active_theme.border_subtle))
                            .px(px(9.0))
                            .py(px(10.0))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                // Top row: Aa sample, ~/ path chip, and accent bar preview.
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(17.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(swatch.swatch_fg))
                                            .child("Aa"),
                                    )
                                    .child(
                                        div()
                                            .w(px(32.0))
                                            .h(px(22.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(swatch.swatch_chip_bg))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .font_family(FONT_MONO_FAMILY)
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(swatch.swatch_fg))
                                            .child("~/"),
                                    )
                                    .child(
                                        div()
                                            .w(px(18.0))
                                            .h(px(22.0))
                                            .rounded(px(5.0))
                                            .bg(rgb(swatch.swatch_bar_bg))
                                            .pb(px(4.0))
                                            .flex()
                                            .items_end()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w(px(8.0))
                                                    .h(px(2.0))
                                                    .rounded(px(1.0))
                                                    .bg(rgba(0xFFFF_FFBB)),
                                            ),
                                    ),
                            )
                            .child(
                                // Bottom row: 8 overlapping circular palette dots.
                                div().flex().items_center().children(dots),
                            ),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .font_weight(label_weight)
                    .text_color(label_color)
                    .child(swatch.name.clone()),
            )
            .into_any_element()
    }

    /// Light, Dark or System: one switch instead of a label over each group.
    fn render_mode_switch(
        &self,
        theme: &ThemeTokens,
        follows_system: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choices: [(&'static str, Option<ThemeMode>); 3] = [
            ("Light", Some(ThemeMode::Light)),
            ("Dark", Some(ThemeMode::Dark)),
            ("System", None),
        ];
        let buttons = choices.into_iter().map(|(label, mode)| {
            let selected = match mode {
                None => follows_system,
                Some(mode) => !follows_system && theme.mode == mode,
            };
            div()
                .id(SharedString::from(format!("theme-mode-{label}")))
                .h(px(26.0))
                .px(px(12.0))
                .rounded_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::NORMAL)
                .text_color(if selected {
                    rgb(theme.text_primary)
                } else {
                    rgb(theme.text_muted)
                })
                .when(selected, |el| el.bg(rgba(theme.control_active_bg)))
                .when(!selected, |el| {
                    el.hover(|s| s.text_color(rgb(theme.text_secondary)))
                })
                .shadow(self.ring(&Pick::Mode(mode), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Mode(mode), window, cx);
                }))
                .child(label)
        });
        div()
            .p(px(3.0))
            .rounded_full()
            .bg(rgba(theme.control_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .gap(px(2.0))
            .children(buttons)
            .into_any_element()
    }

    /// "Motion": Full or Less. Less is also what the computer's own
    /// "Reduce motion" setting gives, and then the switch cannot undo it.
    fn render_motion_switch(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> AnyElement {
        let by_system = crate::platform::system_reduce_motion();
        let less = by_system || cx.global::<ThemeStore>().settings.less_motion;
        let buttons = [("Full", false), ("Less", true)]
            .into_iter()
            .map(|(label, wants_less)| {
                let selected = less == wants_less;
                let locked = by_system && !wants_less;
                div()
                    .id(SharedString::from(format!("motion-{label}")))
                    .h(px(26.0))
                    .px(px(12.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .when(!locked, |el| el.cursor_pointer())
                    .when(locked, |el| el.opacity(0.45))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(if selected {
                        rgb(theme.text_primary)
                    } else {
                        rgb(theme.text_muted)
                    })
                    .when(selected, |el| el.bg(rgba(theme.control_active_bg)))
                    .when(!selected && !locked, |el| {
                        el.hover(|s| s.text_color(rgb(theme.text_secondary)))
                    })
                    .shadow(self.ring(&Pick::Motion(wants_less), theme))
                    .when(!locked, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.pick(Pick::Motion(wants_less), window, cx);
                        }))
                    })
                    .child(label)
            });
        div()
            .px(px(18.0))
            .min_h(px(48.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(if by_system {
                        "less motion, because your computer is set to reduce motion"
                    } else {
                        "motion"
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .p(px(3.0))
                    .rounded_full()
                    .bg(rgba(theme.control_bg))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .children(buttons),
            )
            .into_any_element()
    }

    /// One pill of a switch, in the look of the switches above.
    fn pill(
        id: &str,
        label: &str,
        selected: bool,
        theme: &ThemeTokens,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(SharedString::from(id.to_string()))
            .h(px(26.0))
            .px(px(12.0))
            .rounded_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(FontWeight::NORMAL)
            .text_color(if selected {
                rgb(theme.text_primary)
            } else {
                rgb(theme.text_muted)
            })
            .when(selected, |el| el.bg(rgba(theme.control_active_bg)))
            .when(!selected, |el| {
                el.hover(|s| s.text_color(rgb(theme.text_secondary)))
            })
            .child(label.to_string())
    }

    /// A row of the panel: a label outside, and the pills inside a group.
    fn switch_row(
        label: String,
        pills: Vec<gpui::Stateful<gpui::Div>>,
        theme: &ThemeTokens,
    ) -> gpui::Div {
        div()
            .px(px(18.0))
            .h(px(48.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
            .child(
                div()
                    .p(px(3.0))
                    .rounded_full()
                    .bg(rgba(theme.control_bg))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .children(pills),
            )
    }

    /// "updates": the version that runs, and a button that looks for a
    /// newer one now. When something went wrong, or the install is a
    /// command, one sentence says so under the row.
    fn render_updates(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> AnyElement {
        let Some(center) = cx.try_global::<UpdateCenter>() else {
            return div().into_any_element();
        };
        let have = center.current.to_string();
        let label = match &center.phase {
            Phase::Checking => "updates, looking now".to_string(),
            Phase::UpToDate => "updates, you have the newest one".to_string(),
            Phase::Available(release) => format!("updates, {} is ready", release.version),
            Phase::Installing(version) => format!("updates, installing {version}"),
            Phase::Command(version, _) => format!("updates, {version} is ready"),
            Phase::Idle | Phase::Failed(_) | Phase::InstallFailed(_) => {
                format!("updates, you have {have}")
            }
        };
        let working = center.working();
        let by_itself = center.installs_by_itself();
        let sentence: Option<(bool, String)> = match &center.phase {
            Phase::Failed(said) | Phase::InstallFailed(said) => Some((true, said.clone())),
            _ => None,
        };
        let command = match &center.phase {
            Phase::Command(_, command) => Some(command.clone()),
            _ => None,
        };
        let settings = &cx.global::<ThemeStore>().settings;
        let mode: u8 = if !settings.auto_check_updates {
            0
        } else if settings.auto_install_updates && by_itself {
            2
        } else {
            1
        };
        let prereleases = settings.include_prereleases;

        let check = Self::pill("updates-check-now", "Check now", false, theme)
            .shadow(self.ring(&Pick::CheckNow, theme))
            .when(working, |el| el.opacity(0.5).cursor_default())
            .when(!working, |el| {
                el.text_color(rgb(theme.text_primary))
                    .bg(rgba(theme.control_active_bg))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::CheckNow, window, cx);
                    }))
            });
        let mut modes = vec![
            ("updates-auto-off", "Off"),
            ("updates-auto-ask", "Ask first"),
        ];
        // Only a Mac checks who made the file, so only a Mac installs by
        // itself; the others ask first.
        if by_itself {
            modes.push(("updates-auto-install", "Install by itself"));
        }
        let automatic: Vec<_> = modes
            .into_iter()
            .enumerate()
            .map(|(n, (id, label))| {
                let n = n as u8;
                Self::pill(id, label, mode == n, theme)
                    .shadow(self.ring(&Pick::Auto(n), theme))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::Auto(n), window, cx);
                    }))
            })
            .collect();
        let pre_pills: Vec<_> = [
            ("updates-pre-skip", "Skip", false),
            ("updates-pre-include", "Include", true),
        ]
        .into_iter()
        .map(|(id, label, on)| {
            Self::pill(id, label, prereleases == on, theme)
                .shadow(self.ring(&Pick::Prereleases(on), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Prereleases(on), window, cx);
                }))
        })
        .collect();

        div()
            .flex()
            .flex_col()
            .child(Self::switch_row(label, vec![check], theme))
            .when_some(sentence, |el, (bad, said)| {
                el.child(
                    div()
                        .px(px(18.0))
                        .pb(px(12.0))
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(if bad {
                            rgb(theme.accent_danger)
                        } else {
                            rgb(theme.text_secondary)
                        })
                        .child(said),
                )
            })
            .when_some(command, |el, command| {
                el.child(
                    div()
                        .px(px(18.0))
                        .pb(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .text_color(rgb(theme.text_secondary))
                                .child("this copy of und was installed with apt, so run this in a terminal to update"),
                        )
                        .child(
                            div()
                                .id("updates-command")
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(12.5))
                                .text_color(rgb(theme.text_primary))
                                .child(command),
                        ),
                )
            })
            .child(Self::switch_row("automatic updates".to_string(), automatic, theme))
            .child(Self::switch_row("pre-releases".to_string(), pre_pills, theme))
            .into_any_element()
    }

    /// "command line tool": whether `und` is installed, up to date, or needs a
    /// click or terminal command, right under `updates`.
    fn render_cli_tool(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> AnyElement {
        let Some(cli) = cx.try_global::<CliToolCenter>() else {
            return div().into_any_element();
        };
        let label = cli.status_line();
        let working = cli.working();
        let action = cli.primary_action();
        let hint = cli.command_hint();
        let note = cli.note();
        let error = cli.error.clone();

        let header = if let Some((id, button_label, cli_action)) = action {
            let pick = Self::cli_pick(cli_action);
            let pill = Self::pill(id, button_label, false, theme)
                .debug_selector(move || id.to_string())
                .shadow(self.ring(&pick, theme))
                .when(working, |el| el.opacity(0.5).cursor_default())
                .when(!working, |el| {
                    el.text_color(rgb(theme.text_primary))
                        .bg(rgba(theme.control_active_bg))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.pick(pick.clone(), window, cx);
                        }))
                });
            div()
                .px(px(18.0))
                .min_h(px(48.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .id("cli-tool-status")
                        .debug_selector(|| "cli-tool-status".to_string())
                        .min_w_0()
                        .flex_1()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(label),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .p(px(3.0))
                        .rounded_full()
                        .bg(rgba(theme.control_bg))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(pill),
                )
        } else {
            div()
                .px(px(18.0))
                .min_h(px(48.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .items_center()
                .child(
                    div()
                        .id("cli-tool-status")
                        .debug_selector(|| "cli-tool-status".to_string())
                        .min_w_0()
                        .flex_1()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(label),
                )
        };

        let copy_label = if self.cli_copied { "Copied" } else { "Copy" };

        div()
            .id("cli-tool-row")
            .debug_selector(|| "cli-tool-row".to_string())
            .flex()
            .flex_col()
            .child(header)
            .when_some(error, |el, err| {
                el.child(
                    div()
                        .id("cli-tool-error")
                        .debug_selector(|| "cli-tool-error".to_string())
                        .px(px(18.0))
                        .pb(px(12.0))
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.accent_danger))
                        .child(err),
                )
            })
            .when_some(hint, |el, (instruction, command)| {
                let copy_pill = Self::pill("cli-tool-copy", copy_label, false, theme)
                    .debug_selector(|| "cli-tool-copy".to_string())
                    .shadow(self.ring(&Pick::CliCopy, theme))
                    .text_color(rgb(theme.text_primary))
                    .bg(rgba(theme.control_active_bg))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::CliCopy, window, cx);
                    }));
                el.child(
                    div()
                        .px(px(18.0))
                        .pb(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .text_color(rgb(theme.text_secondary))
                                .child(instruction),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("cli-tool-command")
                                        .debug_selector(|| "cli-tool-command".to_string())
                                        .min_w_0()
                                        .flex_1()
                                        .font_family(FONT_MONO_FAMILY)
                                        .text_size(px(12.0))
                                        .text_color(rgb(theme.text_primary))
                                        .child(command),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .p(px(3.0))
                                        .rounded_full()
                                        .bg(rgba(theme.control_bg))
                                        .border_1()
                                        .border_color(rgba(theme.border_subtle))
                                        .flex()
                                        .items_center()
                                        .child(copy_pill),
                                ),
                        ),
                )
            })
            .when_some(note, |el, text| {
                el.child(
                    div()
                        .px(px(18.0))
                        .pb(px(12.0))
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(text),
                )
            })
            .into_any_element()
    }

    /// "agent" and the current choice. A click opens the screen that
    /// chooses it (`ChooseAgent`, handled by the window).
    fn render_agent_row(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> AnyElement {
        let said = crate::views::welcome::agent_said(cx);
        div()
            .id("agent-row")
            .px(px(18.0))
            .h(px(48.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.pick(Pick::Agent, window, cx);
            }))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child("agent"),
            )
            .child(
                div()
                    .h(px(26.0))
                    .px(px(12.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .bg(rgba(theme.control_active_bg))
                    .shadow(self.ring(&Pick::Agent, theme))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .text_color(rgb(theme.text_primary))
                    .child(said),
            )
            .into_any_element()
    }

    /// "Sounds": off, or on at one of three loudnesses. Apart from
    /// "motion": less motion keeps the sounds. A choice plays a sound at
    /// its new loudness, so the person hears what they picked.
    fn render_sound_switch(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> AnyElement {
        let settings = &cx.global::<ThemeStore>().settings;
        let now = settings.sounds.then_some(settings.sound_loudness);
        let choices = std::iter::once(None).chain(Loudness::ALL.map(Some));
        let buttons = choices.map(|choice| {
            let label = choice.map_or("Off", Loudness::word);
            let selected = now == choice;
            div()
                .id(SharedString::from(format!("sounds-{label}")))
                .h(px(26.0))
                .px(px(12.0))
                .rounded_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::NORMAL)
                .text_color(if selected {
                    rgb(theme.text_primary)
                } else {
                    rgb(theme.text_muted)
                })
                .when(selected, |el| el.bg(rgba(theme.control_active_bg)))
                .when(!selected, |el| {
                    el.hover(|s| s.text_color(rgb(theme.text_secondary)))
                })
                .shadow(self.ring(&Pick::Sound(choice), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Sound(choice), window, cx);
                }))
                .child(label)
        });
        div()
            .px(px(18.0))
            .h(px(48.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child("sounds"),
            )
            .child(
                div()
                    .p(px(3.0))
                    .rounded_full()
                    .bg(rgba(theme.control_bg))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .children(buttons),
            )
            .into_any_element()
    }

    /// The tile at the end of the last row that opens a theme file.
    fn render_import_tile(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("import-theme-btn")
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .group("import-tile")
            .rounded(px(15.0))
            .shadow(self.ring(&Pick::Import, theme))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.pick(Pick::Import, window, cx);
            }))
            .child(
                div().w(px(126.0)).h(px(84.0)).p(px(4.0)).child(
                    div()
                        .size_full()
                        .rounded(px(11.0))
                        .border_1()
                        .border_color(rgba(theme.border_strong))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(2.0))
                        .group_hover("import-tile", |s| s.bg(rgba(theme.control_hover_bg)))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(22.0))
                                .line_height(px(24.0))
                                .text_color(rgb(theme.text_secondary))
                                .child("+"),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .child("Ghostty, Zed, iTerm"),
                        ),
                ),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_muted))
                    .group_hover("import-tile", |s| s.text_color(rgb(theme.text_primary)))
                    .child("Import a theme"),
            )
            .into_any_element()
    }
}

impl Default for ThemesPopover {
    fn default() -> Self {
        Self::new()
    }
}

/// Swatches in one row of the panel.
const SWATCHES_PER_ROW: usize = 3;

impl Render for ThemesPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The panel never grows taller than the window: it scrolls instead.
        let tallest = window.viewport_size().height - px(68.0);
        let store = cx.global::<ThemeStore>();
        let theme = store.active.clone();
        let follows_system = store.settings.mode_override.is_none();
        let editor_pref = store.settings.editor;
        let imported_themes = store.settings.imported_themes.clone();

        let light_swatches: Vec<ThemeTokens> = ThemeId::builtin_light()
            .iter()
            .filter_map(ThemeTokens::builtin)
            .collect();
        let dark_swatches: Vec<ThemeTokens> = ThemeId::builtin_dark()
            .iter()
            .filter_map(ThemeTokens::builtin)
            .collect();

        let shadow_color = match theme.mode {
            ThemeMode::Light => hsla(0.6, 0.2, 0.08, 0.16),
            ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.55),
        };

        // Light themes, then dark ones, then imported ones and the import
        // tile, three to a row. The swatches show which is which.
        let mut tiles: Vec<AnyElement> = light_swatches
            .iter()
            .chain(dark_swatches.iter())
            .chain(imported_themes.iter())
            .map(|swatch| self.render_swatch(swatch, swatch.id == theme.id, &theme, cx))
            .collect();
        tiles.push(self.render_import_tile(&theme, cx));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            let row: Vec<AnyElement> = tiles.by_ref().take(SWATCHES_PER_ROW).collect();
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .children(row)
                    .into_any_element(),
            );
        }

        let editor_buttons = EditorPreference::ALL
            .into_iter()
            .map(|pref| {
                let selected = pref == editor_pref;
                let id = SharedString::from(format!("editor-pref-{}", pref.label()));
                div()
                    .id(id)
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(if selected {
                        rgb(theme.text_primary)
                    } else {
                        rgb(theme.text_muted)
                    })
                    .when(selected, |el| el.bg(rgba(theme.control_active_bg)))
                    .when(!selected, |el| {
                        el.hover(|s| s.text_color(rgb(theme.text_secondary)))
                    })
                    .shadow(self.ring(&Pick::Editor(pref), &theme))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::Editor(pref), window, cx);
                    }))
                    .child(pref.label())
            })
            .collect::<Vec<_>>();

        div()
            .id("themes-popover-card")
            .w(px(436.0))
            .max_h(tallest)
            .overflow_y_scroll()
            .rounded(px(16.0))
            .bg(rgb(theme.popover_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .shadow(vec![BoxShadow {
                color: shadow_color,
                offset: point(px(0.0), px(18.0)),
                blur_radius: px(44.0),
                spread_radius: px(-4.0),
            }])
            .flex()
            .flex_col()
            // The ring of the keys goes when the mouse moves.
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
            // Consume clicks inside the popover so backdrop clicks do not dismiss it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .px(px(18.0))
                    .pt(px(16.0))
                    .pb(px(14.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(15.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.text_primary))
                            .child("themes"),
                    )
                    .child(self.render_mode_switch(&theme, follows_system, cx)),
            )
            .child(
                div()
                    .px(px(14.0))
                    .pb(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(rows),
            )
            .children(self.status_message.as_ref().map(|(is_err, msg)| {
                div()
                    .px(px(18.0))
                    .pb(px(12.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .text_color(if *is_err {
                        rgb(theme.accent_danger)
                    } else {
                        rgb(theme.accent_success)
                    })
                    .child(msg.clone())
            }))
            .child(self.render_motion_switch(&theme, cx))
            .child(self.render_sound_switch(&theme, cx))
            .child(
                div()
                    .px(px(18.0))
                    .h(px(48.0))
                    .border_t_1()
                    .border_color(rgba(theme.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text_secondary))
                            .child("open code in"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .children(editor_buttons),
                    ),
            )
            .child(self.render_updates(&theme, cx))
            .child(self.render_cli_tool(&theme, cx))
            .child(self.render_agent_row(&theme, cx))
    }
}
