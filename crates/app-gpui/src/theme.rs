//! Theme tokens, settings persistence (shared from `und-scene`), and GPUI
//! `ThemeStore` global state.

use std::path::Path;

use gpui::{rgb, rgba, Global, Rgba, WindowAppearance};
use und_core::agents;

pub use und_scene::theme::*;

/// Converts GPUI `WindowAppearance` into `und_scene::theme::ThemeMode`.
pub fn theme_mode_from_window_appearance(appearance: WindowAppearance) -> ThemeMode {
    match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
    }
}

/// GPUI color helpers on `ThemeTokens`.
pub trait ThemeTokensGpui {
    fn active_ring_color_gpui(&self) -> Rgba;
    fn window_surface_gpui(&self, use_glass: bool) -> Rgba;
}

impl ThemeTokensGpui for ThemeTokens {
    fn active_ring_color_gpui(&self) -> Rgba {
        match self.mode {
            ThemeMode::Light => rgb(0x2563EB),
            ThemeMode::Dark => rgb(0x6BA8EB),
        }
    }

    fn window_surface_gpui(&self, use_glass: bool) -> Rgba {
        if use_glass {
            rgba(self.window_bg)
        } else {
            rgb(self.window_bg_opaque)
        }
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
        self.system_mode = theme_mode_from_window_appearance(appearance);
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
    #[allow(dead_code, reason = "the offer reads the settings it is given")]
    pub fn explain_allowed(&self, root: &Path, agent: &agents::AgentCommand) -> bool {
        self.settings.explain_allowed(root, agent)
    }

    /// Keeps the yes in the person's settings file, never in the project.
    pub fn allow_explain(&mut self, root: &Path, agent: &agents::AgentCommand) {
        self.settings.allow_explain(root, agent);
        self.settings.save_background();
    }
}
