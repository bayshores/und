//! Adding and removing screenshots in the app (board B7, #285):
//! choose via GPUI's file prompt, paste with Cmd/Ctrl-V, or drop an image file
//! on the window, then point at the code block behind it and keep or cancel.

use std::path::{Path, PathBuf};

use gpui::{ClipboardEntry, Context};
use und_core::screens::{self, NotAdded, Source};
use und_core::store::Store;

use super::*;
use crate::canvas::screens::{
    app_shelf, load_screens, pending_candidates, CandidatePicker, PendingScreen, PendingSource,
};
use crate::sound::{self, Moment};

/// True when a dropped path is an image file (never a directory) that should
/// enter the add-screenshot flow while a project is open, instead of scanning
/// its parent folder.
pub(super) fn is_image_drop_path(path: &Path) -> bool {
    if path.is_dir() {
        return false;
    }
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" | "bmp" | "tif" | "tiff"
            )
        })
}

fn refusal_sentence(err: &anyhow::Error) -> String {
    if let Some(not_added) = err.downcast_ref::<NotAdded>() {
        not_added.sentence.clone()
    } else {
        err.to_string()
    }
}

impl ShellWindow {
    /// True when the picture is currently front-and-center and ready to accept
    /// a chosen, pasted, or dropped screenshot.
    pub(super) fn can_add_screenshot_now(&self) -> bool {
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map && !proj.search_open);
        on_map
            && self.shows_parts()
            && self.scanning.is_none()
            && self.ways_in.is_none()
            && self.agent_screen.is_none()
            && self.make_yours.is_none()
            && !self.themes_open
            && !self.projects_open
            && self.parts.follow.is_none()
            && self.parts.found.is_none()
            && self.parts.explain.is_none()
            && !self.parts.edit.typing()
    }

    /// Starts adding a screenshot (`S` or clicking `"Add a screenshot"`):
    /// - Calls `und_core::screens::candidates` (which reads names/metadata only
    ///   and never opens or decodes candidate image files).
    /// - If one or more candidates exist, opens the `"found in your project"`
    ///   picker alongside `"Choose another file"` (#286).
    /// - If no candidates exist, goes straight to `#285`'s file chooser so
    ///   there is no extra click.
    pub(super) fn prompt_add_screenshot(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        if !self.shows_parts() {
            return;
        }
        if proj.foreign {
            self.parts.screen_warning = Some(und_core::trust::FOREIGN_MAP.to_string());
            sound::play(Moment::Error);
            cx.notify();
            return;
        }
        let found = screens::candidates(&proj.root, &proj.index);
        if let Some(picker) = CandidatePicker::from_paths(&proj.root, found) {
            self.parts.begin_candidate_picker(picker);
            sound::play(Moment::Select);
            cx.notify();
            return;
        }
        self.open_screenshot_file_chooser(cx);
    }

    /// Opens GPUI's native file chooser for picking a screenshot image (`Source::Person`).
    ///
    /// In headless tests (`#[cfg(test)]`), an injected `next_screenshot_path`
    /// is consumed directly so tests never open native OS dialogs.
    pub(super) fn open_screenshot_file_chooser(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        if !self.shows_parts() {
            return;
        }
        if proj.foreign {
            self.parts.screen_warning = Some(und_core::trust::FOREIGN_MAP.to_string());
            sound::play(Moment::Error);
            cx.notify();
            return;
        }
        let closed_picker = self.parts.cancel_candidate_picker();
        #[cfg(test)]
        {
            self.screenshot_file_chooser_opened += 1;
            if let Some(path) = self.next_screenshot_path.take() {
                self.begin_add_screenshot_path(path, cx);
                return;
            }
            if closed_picker {
                cx.notify();
            }
        }
        #[cfg(not(test))]
        {
            if closed_picker {
                cx.notify();
            }
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Choose a screenshot".into()),
            });
            cx.spawn(async move |this, cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(file) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update(cx, |view, cx| {
                    view.begin_add_screenshot_path(file, cx);
                });
            })
            .detach();
        }
    }

    /// Picks candidate `idx` from `"found in your project"` and enters
    /// point-at-code mode with `Source::Project` (without opening the file).
    pub(super) fn pick_project_candidate_at(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(path) = self.parts.take_candidate_at(idx) else {
            return;
        };
        self.begin_add_screenshot_project_path(path, cx);
    }

    /// Picks the highlighted candidate from `"found in your project"` and
    /// enters point-at-code mode with `Source::Project`.
    pub(super) fn pick_chosen_candidate(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.parts.take_chosen_candidate() else {
            return;
        };
        self.begin_add_screenshot_project_path(path, cx);
    }

    /// Starts point-at-code mode for a screenshot file path chosen or dropped
    /// by the person (`Source::Person`).
    pub(crate) fn begin_add_screenshot_path(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> bool {
        self.begin_pending_screen(PendingSource::File(path), cx)
    }

    /// Starts point-at-code mode for a project candidate image (`Source::Project`).
    /// Never opens or decodes the image file until the person confirms (`Keep`).
    pub(crate) fn begin_add_screenshot_project_path(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> bool {
        self.begin_pending_screen(PendingSource::ProjectFile(path), cx)
    }

    /// Starts point-at-code mode for pasted screenshot bytes.
    pub(crate) fn begin_add_screenshot_bytes(
        &mut self,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.begin_pending_screen(PendingSource::Bytes(bytes), cx)
    }

    fn begin_pending_screen(&mut self, source: PendingSource, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if !self.shows_parts() {
            return false;
        }
        if proj.foreign {
            self.parts.screen_warning = Some(und_core::trust::FOREIGN_MAP.to_string());
            sound::play(Moment::Error);
            cx.notify();
            return false;
        }
        let Some(picture) = self.parts.picture(&proj.root) else {
            return false;
        };
        let Some((candidates, chosen)) =
            pending_candidates(&proj.index, &picture, self.parts.shows_by_feature())
        else {
            self.parts.screen_warning =
                Some("this picture has no function block to attach a screenshot to".to_string());
            sound::play(Moment::Error);
            cx.notify();
            return false;
        };
        self.parts.begin_pending_screen(PendingScreen {
            source,
            candidates,
            chosen,
        });
        sound::play(Moment::Select);
        cx.notify();
        true
    }

    /// Reads an image from the clipboard on Cmd-V / Ctrl-V and starts
    /// point-at-code mode. Returns `false` if the clipboard holds no image or
    /// the picture is not active.
    pub(super) fn try_paste_screenshot(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_add_screenshot_now() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let bytes = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image.bytes.clone()),
            ClipboardEntry::String(_) => None,
        });
        let Some(bytes) = bytes else {
            return false;
        };
        let _ = self.begin_add_screenshot_bytes(bytes, cx);
        true
    }

    /// Handles a file or folder dropped onto the window: an image file dropped
    /// while a project's picture is open enters the add-screenshot flow; a
    /// folder (or any drop without an open picture) scans as a project.
    pub(crate) fn handle_dropped_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.can_add_screenshot_now() && is_image_drop_path(&path) {
            self.begin_add_screenshot_path(path, cx);
        } else {
            self.start_scan(path, cx);
        }
    }

    /// Confirms the pending screenshot (`Enter` / `Keep`), storing it through
    /// `und_core::screens` (`Source::Person`) and reloading screenshots on
    /// success, or showing `NotAdded.sentence` in warning color on refusal.
    pub(super) fn keep_pending_screen(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.parts.pending_screen.take() else {
            return;
        };
        let Some(cand) = pending.current() else {
            cx.notify();
            return;
        };
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let db = Store::default_path(&proj.root);
        let store = match Store::open(&db) {
            Ok(store) => store,
            Err(err) => {
                self.parts.screen_warning = Some(err.to_string());
                sound::play(Moment::Error);
                cx.notify();
                return;
            }
        };
        let Some(shelf) = app_shelf() else {
            self.parts.screen_warning = Some(
                "und keeps screenshots in your settings folder, but this program could not find one"
                    .to_string(),
            );
            sound::play(Moment::Error);
            cx.notify();
            return;
        };
        let result = match &pending.source {
            PendingSource::File(path) => screens::add(
                &store,
                &shelf,
                path,
                &cand.function_id,
                Source::Person,
                None,
            ),
            PendingSource::ProjectFile(path) => screens::add(
                &store,
                &shelf,
                path,
                &cand.function_id,
                Source::Project,
                None,
            ),
            PendingSource::Bytes(bytes) => screens::add_bytes(
                &store,
                &shelf,
                bytes,
                &cand.function_id,
                Source::Person,
                None,
            ),
        };
        match result {
            Ok(_added) => {
                self.parts.screen_warning = None;
                self.reload_screens_from(&store, &shelf);
            }
            Err(err) => {
                self.parts.screen_warning = Some(refusal_sentence(&err));
                sound::play(Moment::Error);
            }
        }
        cx.notify();
    }

    /// Discards the pending screenshot or closes the project candidate picker
    /// (`Esc` / `Cancel`) without writing.
    pub(super) fn cancel_pending_screen(&mut self, cx: &mut Context<Self>) {
        let closed_pending = self.parts.cancel_pending_screen();
        let closed_picker = self.parts.cancel_candidate_picker();
        if closed_pending || closed_picker {
            cx.notify();
        }
    }

    /// Removes the currently selected screenshot (`Delete` / `Backspace` /
    /// `Remove`) via `und_core::screens::remove` and reloads the picture's
    /// screenshots.
    pub(super) fn remove_selected_screen(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.parts.selected_screen_id() else {
            return;
        };
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        if proj.foreign {
            self.parts.screen_warning = Some(und_core::trust::FOREIGN_MAP.to_string());
            sound::play(Moment::Error);
            cx.notify();
            return;
        }
        let db = Store::default_path(&proj.root);
        let store = match Store::open(&db) {
            Ok(store) => store,
            Err(err) => {
                self.parts.screen_warning = Some(err.to_string());
                sound::play(Moment::Error);
                cx.notify();
                return;
            }
        };
        let Some(shelf) = app_shelf() else {
            self.parts.screen_warning = Some(
                "und keeps screenshots in your settings folder, but this program could not find one"
                    .to_string(),
            );
            sound::play(Moment::Error);
            cx.notify();
            return;
        };
        match screens::remove(&store, &shelf, id) {
            Ok(_) => {
                self.parts.selected = None;
                self.parts.screen_warning = None;
                self.reload_screens_from(&store, &shelf);
            }
            Err(err) => {
                self.parts.screen_warning = Some(refusal_sentence(&err));
                sound::play(Moment::Error);
            }
        }
        cx.notify();
    }

    fn reload_screens_from(&mut self, store: &Store, shelf: &und_core::screens::Shelf) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let loaded = load_screens(&proj.index, store, shelf);
        self.parts.set_screens(&proj.root, loaded);
    }
}
