//! Compatibility re-exports for the multi-section Settings overlay (`views/settings/`).
//!
//! Existing imports (`ThemesPopover`, `Pick`, `PanelKey`) keep working while
//! new callers can import directly from `crate::views::settings`.

#[allow(unused_imports)]
pub use crate::views::settings::{
    PanelKey, Pick, SettingsPopover as ThemesPopover, SettingsSection,
};
