//! The Changes panel while no changed file is opened.
//!
//! It lists the files the Stack marks, under the same names: "Edited",
//! "New" and "Might be affected", then the tests to run. A click on an
//! edited or new file opens what changed in it (`diff_sheet`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, list, px, rgb, rgba, AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement,
    ListAlignment, ListState, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window,
};
use und_core::impact::{
    AffectedFile, ChangeStatus, ChangedFile, Impact, COMMIT_EXAMPLES, GIT_DID_NOT_RUN,
    NOT_A_COMMIT_NAME, NOT_A_GIT_PROJECT, NO_COMMITS_YET, NO_COMMIT_CALLED,
};
use und_core::lang::is_test_path;
use und_core::plain::plain_role_for_file;
use und_core::view::GraphIndex;

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::parts_explain::RunNow;
use crate::canvas::parts_frame::{with_commas, RunRow};
use crate::state::{ChangesStateSlot, GitCommitOption};
use crate::theme::ThemeTokens;
use crate::views::frame::{actions_row, main_pill, quiet_pill};

/// High-level display category for the Changes tab (used by UI and unit tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesViewKind {
    Loading,
    /// The project's folder was moved or deleted while it was open.
    FolderGone,
    NotGitRepo,
    NoCommitsYet,
    Error,
    EmptyCleanTree,
    HasChanges,
}

/// The error of a reading of the changes while the project's folder is
/// gone. Git would call such a folder "not a git repository", and the
/// tab would wrongly ask the person to run `git init` in it.
pub const FOLDER_GONE: &str = "the project's folder was moved or deleted";

/// Classifies the current `ChangesStateSlot` into its exact visual state.
pub fn classify_changes_state(state: &ChangesStateSlot) -> ChangesViewKind {
    if state.loading && state.impact.is_none() {
        return ChangesViewKind::Loading;
    }
    if let Some(ref err) = state.error {
        if err == FOLDER_GONE {
            return ChangesViewKind::FolderGone;
        }
        let lower = err.to_ascii_lowercase();
        // Core builds these messages from the same words, so the two
        // cannot drift apart. "not a git repository" is git's own words.
        if lower.contains(NOT_A_GIT_PROJECT) || lower.contains("not a git repository") {
            return ChangesViewKind::NotGitRepo;
        }
        if lower.contains(NO_COMMITS_YET) {
            return ChangesViewKind::NoCommitsYet;
        }
        return ChangesViewKind::Error;
    }
    match &state.impact {
        Some(impact) if !impact.changed.is_empty() => ChangesViewKind::HasChanges,
        Some(_) => ChangesViewKind::EmptyCleanTree,
        None => ChangesViewKind::Loading,
    }
}

/// Core's message for a git error, in the app's voice. The command line
/// prints core's words as they are; the app rewords the ones it knows.
/// Git's own messages stay as git wrote them.
pub fn spoken_git_error(error: &str) -> String {
    if let Some(rest) = error.strip_prefix(GIT_DID_NOT_RUN) {
        return format!(
            "couldn't run Git{}",
            rest.replace(". Is git installed?", ". is Git installed?")
        );
    }
    let Some(head) = error.strip_suffix(COMMIT_EXAMPLES) else {
        return error.to_string();
    };
    let head = head.trim_end().trim_end_matches('.');
    let try_these = "try HEAD for your last commit, HEAD~1 for the one before it, a branch like main, or a commit id like a1b2c3d";
    if let Some(name) = head.strip_prefix(NO_COMMIT_CALLED) {
        return format!(
            "Git has no commit called {}. {try_these}",
            name.trim().trim_matches('`')
        );
    }
    if let Some(name) = head.strip_suffix(NOT_A_COMMIT_NAME) {
        return format!(
            "{} isn't a commit name. {try_these}",
            name.trim().trim_matches('`')
        );
    }
    error.to_string()
}

pub type ChangesUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type ChangesStringAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the Changes main canvas.
pub struct ChangesActions {
    pub on_select_changed_file: ChangesStringAction,
    pub on_inspect_link: ChangesStringAction,
    pub on_copy_test: ChangesStringAction,
    pub on_refresh: ChangesUnitAction,
    pub on_toggle_commit_picker: ChangesUnitAction,
    pub on_select_commit: ChangesStringAction,
    pub on_return_to_map: ChangesUnitAction,
    pub on_walk_change: ChangesUnitAction,
    pub on_explain_change: ChangesUnitAction,
    pub on_confirm_explain_change: ChangesUnitAction,
    pub on_retry_explain_change: ChangesUnitAction,
    pub on_dismiss_explain_change: ChangesUnitAction,
    pub on_stop_explain_change: ChangesUnitAction,
    pub on_other_agent: ChangesUnitAction,
}

/// Cached flattened model and GPUI `ListState` for the virtualized Changes list.
pub struct ChangesListCache {
    list_state: ListState,
    key: Option<ChangesListKey>,
    entries: Rc<Vec<ChangesListEntry>>,
}

impl Default for ChangesListCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ChangesListCache {
    pub fn new() -> Self {
        Self {
            list_state: ListState::new(0, ListAlignment::Top, px(200.0)),
            key: None,
            entries: Rc::new(Vec::new()),
        }
    }

    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// Rebuilds the flattened Changes list model only when inputs affecting
    /// rows, ordering, or section headers change.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure(
        &mut self,
        index: &GraphIndex,
        changes_gen: u64,
        state: &ChangesStateSlot,
        editing: &[String],
        change_run: Option<&RunNow>,
    ) {
        let Some(impact) = state.impact.as_ref() else {
            if !self.entries.is_empty() || self.key.is_some() {
                self.entries = Rc::new(Vec::new());
                self.list_state.reset(0);
                self.key = None;
            }
            return;
        };
        let change_run_kind = change_run
            .and_then(|r| r.row())
            .map_or(0u8, |row| match row {
                RunRow::Offer { .. } => 1,
                RunRow::Working { .. } => 2,
                RunRow::Failed { .. } => 3,
            });
        let new_key = ChangesListKey {
            index_ptr: index as *const GraphIndex as usize,
            changes_gen,
            since: impact.since.clone(),
            changed_len: impact.changed.len(),
            affected_len: impact.affected.len(),
            tests_len: impact.tests.len(),
            first_changed: impact
                .changed
                .first()
                .map(|f| (f.path.clone(), f.added_lines, f.deleted_lines)),
            editing: editing.to_vec(),
            commit_picker_open: state.commit_picker_open,
            recent_commits_len: state.recent_commits.len(),
            change_run_kind,
            has_explanation: state.explanation.is_some(),
            explanation_len: state.explanation.as_ref().map_or(0, |e| e.summary.len()),
            has_copied_notice: state.copied_notice.is_some(),
        };
        if self.key.as_ref() == Some(&new_key) {
            return;
        }

        let entries = build_changes_entries(
            index,
            impact,
            editing,
            state.commit_picker_open,
            change_run_kind != 0,
            state.explanation.is_some(),
            state.copied_notice.is_some(),
        );

        let old_len = self.entries.len();
        let new_len = entries.len();
        let tail_only_toggle = self.key.as_ref().is_some_and(|prev| {
            prev.index_ptr == new_key.index_ptr
                && prev.changes_gen == new_key.changes_gen
                && prev.since == new_key.since
                && prev.changed_len == new_key.changed_len
                && prev.affected_len == new_key.affected_len
                && prev.tests_len == new_key.tests_len
                && prev.first_changed == new_key.first_changed
                && prev.editing == new_key.editing
                && prev.commit_picker_open == new_key.commit_picker_open
                && prev.recent_commits_len == new_key.recent_commits_len
                && prev.change_run_kind == new_key.change_run_kind
                && prev.has_explanation == new_key.has_explanation
                && prev.explanation_len == new_key.explanation_len
                && prev.has_copied_notice != new_key.has_copied_notice
        });

        if tail_only_toggle {
            if new_len > old_len {
                self.list_state.splice(old_len..old_len, new_len - old_len);
            } else {
                self.list_state.splice(new_len..old_len, 0);
            }
        } else {
            self.list_state.reset(new_len);
        }

        self.entries = Rc::new(entries);
        self.key = Some(new_key);
    }

    fn list_state(&self) -> ListState {
        self.list_state.clone()
    }

    fn entries(&self) -> Rc<Vec<ChangesListEntry>> {
        Rc::clone(&self.entries)
    }

    #[cfg(test)]
    pub(crate) fn entry_count(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn list_state_for_test(&self) -> ListState {
        self.list_state.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChangesListKey {
    index_ptr: usize,
    changes_gen: u64,
    since: String,
    changed_len: usize,
    affected_len: usize,
    tests_len: usize,
    first_changed: Option<(String, u32, u32)>,
    editing: Vec<String>,
    commit_picker_open: bool,
    recent_commits_len: usize,
    change_run_kind: u8,
    has_explanation: bool,
    explanation_len: usize,
    has_copied_notice: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionSignKind {
    Edited,
    New,
    Deleted,
    Ring,
    RingWithDot,
}

#[derive(Debug, Clone)]
enum ChangesListEntry {
    CommitPicker,
    ExplainRun,
    ExplainSummary,
    SectionHeader {
        name: &'static str,
        sign: SectionSignKind,
    },
    ChangedRow {
        row_idx: usize,
        path: String,
        role: String,
        second: Option<String>,
        added_lines: u32,
        deleted_lines: u32,
    },
    AffectedRow {
        row_idx: usize,
        path: String,
        role: String,
        second: Option<String>,
    },
    TestRow {
        row_idx: usize,
        path: String,
        role: String,
        second: Option<String>,
    },
    CopiedNotice,
}

#[derive(Debug, Clone)]
enum OwnedRunRow {
    Offer {
        agent: String,
        estimate: usize,
    },
    Working {
        agent: String,
        used: usize,
        estimate: usize,
    },
    Failed {
        error: String,
    },
}

impl OwnedRunRow {
    fn from_run(run: &RunNow) -> Option<Self> {
        match run.row()? {
            RunRow::Offer {
                agent, estimate, ..
            } => Some(Self::Offer {
                agent: agent.to_string(),
                estimate,
            }),
            RunRow::Working {
                agent,
                used,
                estimate,
                ..
            } => Some(Self::Working {
                agent: agent.to_string(),
                used,
                estimate,
            }),
            RunRow::Failed { error } => Some(Self::Failed {
                error: error.to_string(),
            }),
        }
    }
}

fn split_role_and_second(index: &GraphIndex, path: &str) -> (String, Option<String>) {
    let role = file_role_label(index, path);
    let file_name = path.rsplit('/').next().unwrap_or(path).to_string();
    let second = if role == file_name {
        path_line(&role, path)
    } else {
        Some(file_name)
    };
    (role, second)
}

fn build_changes_entries(
    index: &GraphIndex,
    impact: &Impact,
    editing: &[String],
    commit_picker_open: bool,
    has_change_run: bool,
    has_explanation: bool,
    has_copied_notice: bool,
) -> Vec<ChangesListEntry> {
    let mut entries = Vec::new();
    if commit_picker_open {
        entries.push(ChangesListEntry::CommitPicker);
    }
    if has_change_run {
        entries.push(ChangesListEntry::ExplainRun);
    }
    if has_explanation {
        entries.push(ChangesListEntry::ExplainSummary);
    }

    // Partition changed files in a single pass with O(1) `editing` lookup.
    let editing_set: HashSet<&str> = editing.iter().map(String::as_str).collect();
    let mut editing_now = Vec::new();
    let mut edited = Vec::new();
    let mut added = Vec::new();
    let mut deleted = Vec::new();

    for (number, file) in impact.changed.iter().enumerate() {
        let kind = ChangeKind::of(file.status);
        let is_editing = kind != ChangeKind::Deleted && editing_set.contains(file.path.as_str());
        let (role, second) = split_role_and_second(index, &file.path);
        let row = ChangesListEntry::ChangedRow {
            row_idx: number,
            path: file.path.clone(),
            role,
            second,
            added_lines: file.added_lines,
            deleted_lines: file.deleted_lines,
        };
        if is_editing {
            editing_now.push(row);
        } else {
            match kind {
                ChangeKind::Edited => edited.push(row),
                ChangeKind::New => added.push(row),
                ChangeKind::Deleted => deleted.push(row),
            }
        }
    }

    for (name, sign, bucket) in [
        (EDITED_NOW, SectionSignKind::RingWithDot, editing_now),
        ("changed", SectionSignKind::Edited, edited),
        ("new", SectionSignKind::New, added),
        ("deleted", SectionSignKind::Deleted, deleted),
    ] {
        if !bucket.is_empty() {
            entries.push(ChangesListEntry::SectionHeader { name, sign });
            entries.extend(bucket);
        }
    }

    let mut affected_rows = Vec::new();
    for (number, file) in impact
        .affected
        .iter()
        .filter(|file| !is_test_path(&file.path))
        .enumerate()
    {
        let (role, second) = split_role_and_second(index, &file.path);
        affected_rows.push(ChangesListEntry::AffectedRow {
            row_idx: number,
            path: file.path.clone(),
            role,
            second,
        });
    }
    if !affected_rows.is_empty() {
        entries.push(ChangesListEntry::SectionHeader {
            name: "might be affected",
            sign: SectionSignKind::Ring,
        });
        entries.extend(affected_rows);
    }

    if !impact.tests.is_empty() {
        entries.push(ChangesListEntry::SectionHeader {
            name: "tests to run",
            sign: SectionSignKind::Ring,
        });
        for (number, path) in impact.tests.iter().enumerate() {
            let (role, second) = split_role_and_second(index, path);
            entries.push(ChangesListEntry::TestRow {
                row_idx: number,
                path: path.clone(),
                role,
                second,
            });
        }
    }

    if has_copied_notice {
        entries.push(ChangesListEntry::CopiedNotice);
    }
    entries
}

/// Inputs required to render one frame of the Changes main canvas.
pub struct ChangesCanvasProps<'a> {
    pub project_root: &'a Path,
    pub state: &'a ChangesStateSlot,
    pub cache: &'a ChangesListCache,
    /// `true` when the parts picture shows for this project (`PartsState::shows`),
    /// so "Walk this change" can walk hunks on the map.
    pub can_walk_change: bool,
    /// `true` when the map is owned and an agent is configured, so "Explain
    /// this change" can offer an agent explanation when none is stored yet.
    pub can_explain_change: bool,
    /// Active offer, working, or failed agent run for explaining the current
    /// change, rendered as a row on the Changes tab.
    pub change_run: Option<&'a RunNow>,
    pub theme: &'a ThemeTokens,
}

/// The Changes panel while no changed file is opened: the list of all
/// changes, or what to do when there is nothing to list.
pub fn render_changes_panel(props: ChangesCanvasProps<'_>, actions: ChangesActions) -> AnyElement {
    let theme = props.theme;
    let kind = classify_changes_state(props.state);

    match kind {
        ChangesViewKind::Loading => render_status_card(
            "looking for changes",
            "reading the files you changed and finding them on the map",
            theme,
            None,
            None,
        ),
        ChangesViewKind::FolderGone => render_status_card(
            "this project's folder is gone",
            "it was moved or deleted while it was open, so there are no changes to show. go back to the projects to open it again",
            theme,
            None,
            None,
        ),
        ChangesViewKind::NotGitRepo => render_status_card(
            "this folder doesn't use Git",
            "run git init and make a first commit, then your changes show up here. a commit is a saved version of your project",
            theme,
            Some(("Back to the map", actions.on_return_to_map)),
            None,
        ),
        ChangesViewKind::NoCommitsYet => render_status_card(
            "there are no commits yet",
            "make a first commit so und has something to compare your edits with. a commit is a saved version of your project",
            theme,
            Some(("Back to the map", actions.on_return_to_map)),
            Some(("Refresh", actions.on_refresh)),
        ),
        ChangesViewKind::Error => render_status_card(
            "couldn't compare the changes",
            &props
                .state
                .error
                .as_deref()
                .map(spoken_git_error)
                .unwrap_or_else(|| "Git couldn't read the changes".to_string()),
            theme,
            Some(("Compare with last commit", {
                let cb = Rc::clone(&actions.on_select_commit);
                Rc::new(move |w, cx| cb("HEAD".to_string(), w, cx))
            })),
            Some(("Back to the map", actions.on_return_to_map)),
        ),
        ChangesViewKind::EmptyCleanTree => {
            let is_head = props.state.since == "HEAD";
            let can_compare_prev = props
                .state
                .recent_commits
                .iter()
                .any(|c| c.rev == "HEAD~1");
            let title = clean_tree_title(&props.state.since);
            let (primary_label, primary_action, secondary) = if is_head {
                let secondary = if can_compare_prev {
                    let cb = Rc::clone(&actions.on_select_commit);
                    Some((
                        "Compare with commit before",
                        Rc::new(move |w: &mut Window, cx: &mut gpui::App| {
                            cb("HEAD~1".to_string(), w, cx);
                        }) as ChangesUnitAction,
                    ))
                } else {
                    Some(("Back to the map", actions.on_return_to_map))
                };
                ("Refresh", actions.on_refresh, secondary)
            } else {
                (
                    "Pick a commit",
                    actions.on_toggle_commit_picker,
                    Some(("Refresh", actions.on_refresh)),
                )
            };
            let picker = props.state.commit_picker_open.then(|| {
                render_commit_picker(
                    &props.state.recent_commits,
                    &props.state.since,
                    theme,
                    Rc::clone(&actions.on_select_commit),
                )
            });
            render_status_card_with_extra(
                &title,
                "change any file and you'll see it here, with the files that use it",
                theme,
                Some((primary_label, primary_action)),
                secondary,
                picker,
            )
        }
        ChangesViewKind::HasChanges => {
            let Some(impact) = props.state.impact.as_ref() else {
                return div().flex_1().into_any_element();
            };
            render_changes_list(
                props.project_root,
                props.state,
                props.cache,
                props.can_walk_change,
                props.can_explain_change,
                props.change_run,
                impact,
                theme,
                actions,
            )
        }
    }
}

/// Whether the "Explain this change" pill is offered on the Changes tab header.
pub fn should_show_explain_change(
    can_explain_change: bool,
    impact: &Impact,
    state: &ChangesStateSlot,
    change_run_active: bool,
) -> bool {
    can_explain_change
        && impact
            .changed
            .iter()
            .any(|file| !file.diff_hunks.is_empty())
        && state.explanation.is_none()
        && !change_run_active
}

/// The list of all changes, in the panel: the same files the Stack marks,
/// under the same three names, then the tests to run.
#[allow(
    clippy::too_many_arguments,
    reason = "inputs to render the changes list"
)]
fn render_changes_list(
    project_root: &Path,
    state: &ChangesStateSlot,
    cache: &ChangesListCache,
    can_walk_change: bool,
    can_explain_change: bool,
    change_run: Option<&RunNow>,
    impact: &Impact,
    theme: &ThemeTokens,
    actions: ChangesActions,
) -> AnyElement {
    let actions = Rc::new(actions);
    let on_refresh = Rc::clone(&actions.on_refresh);
    let on_toggle_picker = Rc::clone(&actions.on_toggle_commit_picker);
    let on_walk_change = Rc::clone(&actions.on_walk_change);
    let on_explain_change = Rc::clone(&actions.on_explain_change);
    let has_hunks = impact
        .changed
        .iter()
        .any(|file| !file.diff_hunks.is_empty());
    let show_walk = can_walk_change && has_hunks;
    let show_explain =
        should_show_explain_change(can_explain_change, impact, state, change_run.is_some());

    let header = div()
        .flex_shrink_0()
        .px(px(22.0))
        .py(px(14.0))
        .border_b_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .w_full()
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(15.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.text_primary))
                .child(comparison_title(&impact.since)),
        )
        .child(
            actions_row()
                .children(show_walk.then(|| {
                    quiet_pill("changes-walk-btn", "Walk this change", theme)
                        .debug_selector(|| "changes-walk-btn".to_string())
                        .on_click(move |_: &ClickEvent, window, cx| on_walk_change(window, cx))
                }))
                .children(show_explain.then(|| {
                    quiet_pill("changes-explain-btn", "Explain this change", theme)
                        .debug_selector(|| "changes-explain-btn".to_string())
                        .on_click(move |_: &ClickEvent, window, cx| on_explain_change(window, cx))
                }))
                .child(
                    quiet_pill("changes-commit-picker-btn", "Pick a commit", theme)
                        .on_click(move |_: &ClickEvent, window, cx| on_toggle_picker(window, cx)),
                )
                .child(
                    quiet_pill(
                        "changes-refresh-btn",
                        if state.loading {
                            "Looking again"
                        } else {
                            "Refresh"
                        },
                        theme,
                    )
                    .on_click(move |_: &ClickEvent, window, cx| on_refresh(window, cx)),
                ),
        );

    let entries = cache.entries();
    let commits_data: Option<(Vec<GitCommitOption>, String)> = state
        .commit_picker_open
        .then(|| (state.recent_commits.clone(), state.since.clone()));
    let owned_run_row = change_run.and_then(OwnedRunRow::from_run);
    let explanation_summary = state.explanation.as_ref().map(|e| e.summary.clone());
    let copied_notice = state.copied_notice.clone();
    let root_owned: PathBuf = project_root.to_path_buf();
    let theme_owned = theme.clone();

    let virtual_list = list(cache.list_state(), move |ix, _window, _cx| {
        #[cfg(test)]
        crate::perf_counters::record_list_row();
        let Some(entry) = entries.get(ix) else {
            return div().into_any_element();
        };
        let theme = &theme_owned;
        let top_gap = ix > 0;
        match entry {
            ChangesListEntry::CommitPicker => {
                let content = commits_data.as_ref().map(|(commits, active_since)| {
                    render_commit_picker(
                        commits,
                        active_since,
                        theme,
                        Rc::clone(&actions.on_select_commit),
                    )
                });
                div()
                    .w_full()
                    .when(top_gap, |el| el.pt(px(20.0)))
                    .children(content)
                    .into_any_element()
            }
            ChangesListEntry::ExplainRun => {
                let content = owned_run_row
                    .as_ref()
                    .map(|row| render_change_run_row(row, theme, &actions));
                div()
                    .w_full()
                    .when(top_gap, |el| el.pt(px(20.0)))
                    .children(content)
                    .into_any_element()
            }
            ChangesListEntry::ExplainSummary => {
                let content = explanation_summary.as_ref().map(|summary| {
                    div()
                        .id("changes-explain-summary")
                        .debug_selector(|| "changes-explain-summary".to_string())
                        .w_full()
                        .rounded(px(12.0))
                        .bg(rgb(theme.surface_primary))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .px(px(14.0))
                        .py(px(12.0))
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .line_height(px(19.5))
                        .text_color(rgb(theme.text_primary))
                        .child(summary.clone())
                });
                div()
                    .w_full()
                    .when(top_gap, |el| el.pt(px(20.0)))
                    .children(content)
                    .into_any_element()
            }
            ChangesListEntry::SectionHeader { name, sign } => {
                let sign = match sign {
                    SectionSignKind::Edited => SectionSign::Square(ChangeKind::Edited.color(theme)),
                    SectionSignKind::New => SectionSign::Square(ChangeKind::New.color(theme)),
                    SectionSignKind::Deleted => {
                        SectionSign::Square(ChangeKind::Deleted.color(theme))
                    }
                    SectionSignKind::Ring => SectionSign::Ring,
                    SectionSignKind::RingWithDot => {
                        SectionSign::RingWithDot(ChangeKind::Edited.color(theme))
                    }
                };
                div()
                    .w_full()
                    .when(top_gap, |el| el.pt(px(20.0)))
                    .child(section_header_el(name, sign, theme))
                    .into_any_element()
            }
            ChangesListEntry::ChangedRow {
                row_idx,
                path,
                role,
                second,
                added_lines,
                deleted_lines,
            } => {
                let on_select = Rc::clone(&actions.on_select_changed_file);
                let target = path.clone();
                list_row_cached(
                    ("changes-file-row", *row_idx),
                    role,
                    second.as_deref(),
                    theme,
                )
                .child(line_counts_values(*added_lines, *deleted_lines, theme))
                .on_click(move |_: &ClickEvent, window, cx| {
                    on_select(target.clone(), window, cx);
                })
                .into_any_element()
            }
            ChangesListEntry::AffectedRow {
                row_idx,
                path,
                role,
                second,
            } => {
                let on_inspect = Rc::clone(&actions.on_inspect_link);
                let target = path.clone();
                list_row_cached(
                    ("changes-affected-row", *row_idx),
                    role,
                    second.as_deref(),
                    theme,
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    on_inspect(target.clone(), window, cx);
                })
                .into_any_element()
            }
            ChangesListEntry::TestRow {
                row_idx,
                path,
                role,
                second,
            } => {
                let on_copy = Rc::clone(&actions.on_copy_test);
                let root = root_owned.clone();
                let test_path = path.clone();
                list_row_cached(
                    ("changes-test-row", *row_idx),
                    role,
                    second.as_deref(),
                    theme,
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child("Copy command"),
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    let command = suggested_test_command(&root, &test_path);
                    on_copy(command, window, cx);
                })
                .into_any_element()
            }
            ChangesListEntry::CopiedNotice => div()
                .w_full()
                .when(top_gap, |el| el.pt(px(20.0)))
                .children(copied_notice.as_ref().map(|text| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.accent_success))
                        .child(text.clone())
                }))
                .into_any_element(),
        }
    })
    .size_full()
    .px(px(22.0))
    .pt(px(16.0))
    .pb(px(18.0));

    div()
        .id("changes-list-panel")
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .id("changes-list-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .child(virtual_list),
        )
        .into_any_element()
}

/// Renders the offer, working, or failed row for an active change-explanation
/// run on the Changes tab, driven by `RunNow::row` (`RunRow`).
fn render_change_run_row(
    row: &OwnedRunRow,
    theme: &ThemeTokens,
    actions: &ChangesActions,
) -> AnyElement {
    let card = div()
        .id("changes-explain-row")
        .debug_selector(|| "changes-explain-row".to_string())
        .w_full()
        .rounded(px(12.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .px(px(14.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0));

    match row {
        OwnedRunRow::Offer { agent, estimate } => {
            let estimate = *estimate;
            let on_confirm = Rc::clone(&actions.on_confirm_explain_change);
            let on_dismiss = Rc::clone(&actions.on_dismiss_explain_change);
            let on_other = Rc::clone(&actions.on_other_agent);
            let message = if estimate > 0 {
                format!(
                    "{agent} reads this change, about {} tokens",
                    with_commas(estimate)
                )
            } else {
                format!("{agent} reads this change")
            };
            card.child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(message),
            )
            .child(
                actions_row()
                    .child(
                        main_pill("changes-explain-confirm-btn", "Explain it", theme)
                            .debug_selector(|| "changes-explain-confirm-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_confirm(window, cx)),
                    )
                    .child(
                        quiet_pill("changes-explain-dismiss-btn", "Not now", theme)
                            .debug_selector(|| "changes-explain-dismiss-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_dismiss(window, cx)),
                    )
                    .child(
                        quiet_pill("changes-explain-other-agent-btn", "Other agent", theme)
                            .debug_selector(|| "changes-explain-other-agent-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_other(window, cx)),
                    ),
            )
            .into_any_element()
        }
        OwnedRunRow::Working {
            agent,
            used,
            estimate,
        } => {
            let (used, estimate) = (*used, *estimate);
            let on_stop = Rc::clone(&actions.on_stop_explain_change);
            let detail = if estimate > 0 {
                format!(
                    "{agent} is reading this change, {} of about {} tokens used",
                    with_commas(used),
                    with_commas(estimate)
                )
            } else if used > 0 {
                format!(
                    "{agent} is reading this change, {} tokens used",
                    with_commas(used)
                )
            } else {
                format!("{agent} is reading this change")
            };
            card.child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(detail),
            )
            .child(
                actions_row().child(
                    quiet_pill("changes-explain-stop-btn", "Stop", theme)
                        .debug_selector(|| "changes-explain-stop-btn".to_string())
                        .on_click(move |_: &ClickEvent, window, cx| on_stop(window, cx)),
                ),
            )
            .into_any_element()
        }
        OwnedRunRow::Failed { error } => {
            let on_retry = Rc::clone(&actions.on_retry_explain_change);
            let on_dismiss = Rc::clone(&actions.on_dismiss_explain_change);
            card.child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(rgb(theme.accent_danger))
                    .child(error.clone()),
            )
            .child(
                actions_row()
                    .child(
                        main_pill("changes-explain-retry-btn", "Try again", theme)
                            .debug_selector(|| "changes-explain-retry-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_retry(window, cx)),
                    )
                    .child(
                        quiet_pill("changes-explain-dismiss-btn", "Not now", theme)
                            .debug_selector(|| "changes-explain-dismiss-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_dismiss(window, cx)),
                    ),
            )
            .into_any_element()
        }
    }
}

/// The three names a changed file is listed under and marked with on the
/// Stack. A renamed file counts as edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Edited,
    New,
    Deleted,
}

impl ChangeKind {
    pub fn of(status: ChangeStatus) -> Self {
        match status {
            ChangeStatus::Added => Self::New,
            ChangeStatus::Deleted => Self::Deleted,
            ChangeStatus::Modified | ChangeStatus::Renamed => Self::Edited,
        }
    }

    /// The color of its square in the list: the color of its block.
    fn color(self, theme: &ThemeTokens) -> u32 {
        match self {
            Self::Edited => theme.accent_incoming,
            Self::New => theme.accent_success,
            Self::Deleted => theme.accent_danger,
        }
    }
}

/// A heading with its rows. `color` is the color these files have on the
/// Stack; without one the heading gets the ring of "might be affected".
/// The name of the first section: the words the block of such a file
/// has on the Stack.
pub const EDITED_NOW: &str = "someone is changing this now";

/// The section a changed file is listed in: `None` for "someone is changing
/// now", else its kind. A deleted file is not being edited.
#[cfg(test)]
fn section_of(path: &str, status: ChangeStatus, editing: &[String]) -> Option<ChangeKind> {
    let kind = ChangeKind::of(status);
    let edited_now = kind != ChangeKind::Deleted && editing.iter().any(|file| file == path);
    (!edited_now).then_some(kind)
}

/// The small sign before the name of a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionSign {
    /// A square in the color of a kind of change, as on the Stack.
    Square(u32),
    /// A quiet ring: files that were not changed themselves.
    Ring,
    /// A ring with a dot in it: work is going on in these files now.
    RingWithDot(u32),
}

fn section_header_el(name: &'static str, sign: SectionSign, theme: &ThemeTokens) -> AnyElement {
    let sign = match sign {
        SectionSign::Square(color) => div()
            .size(px(10.0))
            .rounded(px(2.5))
            .bg(rgba((color << 8) | 0x55))
            .border_1()
            .border_color(rgb(color)),
        SectionSign::Ring => div()
            .size(px(10.0))
            .rounded_full()
            .border_1()
            .border_color(rgb(theme.text_muted)),
        SectionSign::RingWithDot(color) => div()
            .size(px(12.0))
            .rounded_full()
            .border_1()
            .border_color(rgb(color))
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(4.0)).rounded_full().bg(rgb(color))),
    };
    div()
        .pb(px(6.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(sign.flex_shrink_0())
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme.text_muted))
                .child(name),
        )
        .into_any_element()
}

/// One file of the list: what it is, then its file name. The caller adds
/// what stands at the right, and the click.
fn list_row_cached(
    id: (&'static str, usize),
    role: &str,
    second: Option<&str>,
    theme: &ThemeTokens,
) -> gpui::Stateful<gpui::Div> {
    let hover_bg = rgba(theme.control_hover_bg);
    div()
        .id(id)
        .w_full()
        .h(px(38.0))
        .border_t_1()
        .border_color(rgba(theme.border_subtle))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex_shrink_0()
                .max_w(px(210.0))
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme.text_primary))
                .child(role.to_string()),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .font_family(FONT_MONO_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .children(second.map(str::to_string)),
        )
}

/// "+12 -4": the lines added and taken out of a changed file.
fn line_counts_values(added_lines: u32, deleted_lines: u32, theme: &ThemeTokens) -> gpui::Div {
    let count = |text: String, color: u32| {
        div()
            .font_family(FONT_MONO_FAMILY)
            .text_size(px(11.5))
            .text_color(rgb(color))
            .child(text)
    };
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(8.0))
        .children((added_lines > 0).then(|| count(format!("+{added_lines}"), theme.accent_success)))
        .children(
            (deleted_lines > 0).then(|| count(format!("-{deleted_lines}"), theme.accent_danger)),
        )
}

/// Renders the inline Git commit selector tray toggled by `Change commit`.
fn render_commit_picker(
    commits: &[GitCommitOption],
    active_since: &str,
    theme: &ThemeTokens,
    on_select: ChangesStringAction,
) -> AnyElement {
    let rows = commits
        .iter()
        .enumerate()
        .map(|(idx, commit)| {
            let selected = commit.rev == active_since;
            let rev = commit.rev.clone();
            let cb = Rc::clone(&on_select);
            div()
                .id(SharedString::from(format!("commit-option-{idx}")))
                .w_full()
                .rounded(px(9.0))
                .px(px(12.0))
                .py(px(8.0))
                .bg(if selected {
                    rgb(theme.surface_elevated)
                } else {
                    rgba(0x0000_0000)
                })
                .border_1()
                .border_color(if selected {
                    rgba(theme.border_strong)
                } else {
                    rgba(0x0000_0000)
                })
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme.surface_elevated)))
                .on_click(move |_: &ClickEvent, window, cx| cb(rev.clone(), window, cx))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_baseline()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.accent_outgoing))
                                .child(commit.rev.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .text_color(rgb(theme.text_primary))
                                .child(commit.subject.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(commit.label.clone()),
                )
        })
        .collect::<Vec<_>>();

    div()
        .w_full()
        .rounded(px(14.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .p(px(8.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .children(rows)
        .into_any_element()
}

/// Headline for an empty diff against `since`.
pub(crate) fn clean_tree_title(since: &str) -> String {
    match since {
        "HEAD" => "nothing changed since your last commit".to_string(),
        "HEAD~1" => "nothing changed since the commit before".to_string(),
        other => format!("nothing changed since {other}"),
    }
}

/// Renders a clean centered status card for empty working tree, non-Git folder, or loading.
fn render_status_card(
    title: &str,
    body: &str,
    theme: &ThemeTokens,
    primary_action: Option<(&str, ChangesUnitAction)>,
    secondary_action: Option<(&str, ChangesUnitAction)>,
) -> AnyElement {
    render_status_card_with_extra(title, body, theme, primary_action, secondary_action, None)
}

fn render_status_card_with_extra(
    title: &str,
    body: &str,
    theme: &ThemeTokens,
    primary_action: Option<(&str, ChangesUnitAction)>,
    secondary_action: Option<(&str, ChangesUnitAction)>,
    extra: Option<AnyElement>,
) -> AnyElement {
    let has_actions = primary_action.is_some() || secondary_action.is_some();

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(rgb(theme.canvas_bg))
        .p(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(500.0))
                .rounded(px(16.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .p(px(26.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(19.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.5))
                        .line_height(px(20.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(body.to_string()),
                )
                .children(has_actions.then(|| {
                    div()
                        .pt(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .children(primary_action.map(|(label, cb)| {
                            div()
                                .id("changes-status-primary-btn")
                                .h(px(38.0))
                                .px(px(18.0))
                                .rounded(px(10.0))
                                .bg(rgb(theme.primary_cta_bg))
                                .border_1()
                                .border_color(rgba(theme.border_strong))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.primary_cta_text))
                                .on_click(move |_: &ClickEvent, window, cx| cb(window, cx))
                                .child(label.to_string())
                        }))
                        .children(secondary_action.map(|(label, cb)| {
                            div()
                                .id("changes-status-secondary-btn")
                                .h(px(38.0))
                                .px(px(16.0))
                                .rounded(px(10.0))
                                .bg(rgb(theme.surface_elevated))
                                .border_1()
                                .border_color(rgba(theme.border_subtle))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(theme.text_primary))
                                .hover(|s| s.border_color(rgba(theme.border_strong)))
                                .on_click(move |_: &ClickEvent, window, cx| cb(window, cx))
                                .child(label.to_string())
                        }))
                }))
                .children(extra),
        )
        .into_any_element()
}

/// Loads recent Git commit options for the `Change commit` picker (runs off-thread).
pub fn load_recent_commits(root: &Path) -> Vec<GitCommitOption> {
    let mut options = vec![GitCommitOption {
        rev: "HEAD".to_string(),
        label: "right now".to_string(),
        subject: "your edits since the last commit".to_string(),
    }];

    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "log",
            "-n",
            "6",
            "--format=%h\t%s",
        ])
        .output();

    let Ok(output) = output else {
        return options;
    };
    if !output.status.success() {
        return options;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let log_lines: Vec<(&str, &str)> = stdout
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect();

    if log_lines.len() >= 2 {
        options.push(GitCommitOption {
            rev: "HEAD~1".to_string(),
            label: "the commit before".to_string(),
            subject: log_lines[1].1.to_string(),
        });
    }
    for (idx, &(hash, subject)) in log_lines.iter().skip(1).take(5).enumerate() {
        options.push(GitCommitOption {
            rev: hash.to_string(),
            label: if idx == 0 {
                "1 commit ago".to_string()
            } else {
                format!("{} commits ago", idx + 1)
            },
            subject: subject.to_string(),
        });
    }
    options
}

/// Returns `true` when untouched file `aff` directly calls or imports `changed`.
pub fn affected_links_to_changed(aff: &AffectedFile, changed: &ChangedFile) -> bool {
    if aff.imports.iter().any(|imp| imp == &changed.path) {
        return true;
    }
    let file_prefix = format!("{}#", changed.path);
    aff.uses.iter().any(|sym| {
        sym.id.starts_with(&file_prefix)
            || changed
                .symbols
                .iter()
                .any(|changed_sym| changed_sym.id == sym.id)
    })
}

/// Returns a clean runnable test command for a related test file path.
pub fn suggested_test_command(project_root: &Path, test_path: &str) -> String {
    let lower = test_path.to_ascii_lowercase();
    if lower.ends_with(".rs") {
        if let Some(rest) = test_path.strip_prefix("crates/") {
            if let Some((crate_dir, _)) = rest.split_once('/') {
                if !crate_dir.is_empty()
                    && crate_dir != "."
                    && crate_dir != ".."
                    && !crate_dir.contains('\\')
                {
                    let manifest = project_root
                        .join("crates")
                        .join(crate_dir)
                        .join("Cargo.toml");
                    if let Some(package_name) = cargo_package_name(&manifest) {
                        return format!("cargo test -p {package_name}");
                    }
                }
                return "cargo test".to_string();
            }
        }
        let stem = test_path
            .rsplit('/')
            .next()
            .unwrap_or(test_path)
            .trim_end_matches(".rs");
        return format!("cargo test {stem}");
    }
    if lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
    {
        return format!("npx vitest run {test_path}");
    }
    if lower.ends_with(".py") {
        return format!("pytest {test_path}");
    }
    if lower.ends_with(".go") {
        let dir = test_path.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        return format!("go test ./{dir}/...");
    }
    format!("run the test file {test_path}")
}

/// Reads `[package].name` from a `Cargo.toml` file, returning `None` if the
/// file cannot be read or does not declare a valid package name.
fn cargo_package_name(manifest_path: &Path) -> Option<String> {
    let contents = std::fs::read_to_string(manifest_path).ok()?; // perf-allow: lazy on_click lookup, never called during render
    parse_cargo_package_name(&contents)
}

/// Extracts `[package].name` from `Cargo.toml` text without a full TOML crate.
fn parse_cargo_package_name(contents: &str) -> Option<String> {
    let mut in_package = false;
    for raw_line in contents.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let header = line.split('#').next().unwrap_or("").trim();
            in_package = header
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .is_some_and(|s| !s.starts_with('[') && s.trim() == "package");
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let value = value.trim();
        let (quote, rest) = if let Some(rest) = value.strip_prefix('"') {
            ('"', rest)
        } else {
            ('\'', value.strip_prefix('\'')?)
        };
        let (parsed, after) = rest.split_once(quote)?;
        let trailing = after.trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        if !parsed.is_empty()
            && parsed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Some(parsed.to_string());
        }
        return None;
    }
    None
}

/// Formats the comparison header title for a Git ref.
pub fn comparison_title(since: &str) -> String {
    if since == "HEAD" {
        "since your last commit".to_string()
    } else if since == "HEAD~1" {
        "since the commit before your last one".to_string()
    } else {
        "since that commit".to_string()
    }
}

/// Resolves the plain-English role for a file path inside `GraphIndex`.
/// The second line under a file's name: where the file is. When the name
/// already is the file name, only the folder is left to say, and a file
/// at the top of the project has no second line.
pub fn path_line(role: &str, path: &str) -> Option<String> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    if role != file_name {
        return Some(path.to_string());
    }
    path.rsplit_once('/')
        .map(|(folder, _)| format!("{folder}/"))
}

pub fn file_role_label(index: &GraphIndex, path: &str) -> String {
    if let Some(idx) = index.node_index(path) {
        return plain_role_for_file(&index.nodes()[idx]);
    }
    path.rsplit('/').next().unwrap_or(path).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_saved_a_moment_ago_is_listed_first_and_only_once() {
        let editing = ["src/a.ts".to_string(), "src/gone.ts".to_string()];
        // `None` is the section "someone is changing this now".
        assert_eq!(
            section_of("src/a.ts", ChangeStatus::Modified, &editing),
            None
        );
        assert_eq!(section_of("src/a.ts", ChangeStatus::Added, &editing), None);
        assert_eq!(
            section_of("src/b.ts", ChangeStatus::Modified, &editing),
            Some(ChangeKind::Edited)
        );
        // After its ten seconds the file is under its kind again.
        assert_eq!(
            section_of("src/a.ts", ChangeStatus::Added, &[]),
            Some(ChangeKind::New)
        );
        // A deleted file is not being edited.
        assert_eq!(
            section_of("src/gone.ts", ChangeStatus::Deleted, &editing),
            Some(ChangeKind::Deleted)
        );
    }

    #[test]
    fn the_path_line_does_not_repeat_the_file_name() {
        assert_eq!(
            path_line("Quiz Sheet", "src/views/quiz_sheet.rs").as_deref(),
            Some("src/views/quiz_sheet.rs"),
            "a plain name says nothing about the file"
        );
        assert_eq!(
            path_line("logo.svg", "docs/assets/logo.svg").as_deref(),
            Some("docs/assets/"),
            "the name is the file name: only the folder is new"
        );
        assert_eq!(path_line(".gitignore", ".gitignore"), None);
    }
    use und_core::impact::Symbol;

    /// Core writes the git errors, and the app rewords them. This fails if
    /// core's words change so that the app no longer finds them.
    #[test]
    fn rewords_the_git_errors_core_writes() {
        use std::process::Command;
        let base = std::env::temp_dir().join(format!("und-app-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let git = |args: &[&str]| {
            let done = Command::new("git")
                .arg("-C")
                .arg(&base)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .expect("git is needed for this test");
            assert!(done.status.success(), "git {args:?} failed");
        };
        git(&["init", "-q"]);
        let error = |since: &str| {
            und_core::impact::changes_since(&base, since)
                .unwrap_err()
                .to_string()
        };
        let none_yet = error("HEAD");
        std::fs::write(base.join("a.txt"), "a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        let as_option = error("--all");
        let unknown = error("nope");
        let _ = std::fs::remove_dir_all(&base);

        let mut slot = ChangesStateSlot::default();
        slot.apply_error(none_yet);
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::NoCommitsYet);
        assert_eq!(
            spoken_git_error(&as_option),
            "--all isn't a commit name. try HEAD for your last commit, HEAD~1 for the one before it, a branch like main, or a commit id like a1b2c3d"
        );
        assert_eq!(
            spoken_git_error(&unknown),
            "Git has no commit called nope. try HEAD for your last commit, HEAD~1 for the one before it, a branch like main, or a commit id like a1b2c3d"
        );
        assert_eq!(
            spoken_git_error("could not run git (not found). Is git installed?"),
            "couldn't run Git (not found). is Git installed?"
        );
        assert_eq!(spoken_git_error("fatal: bad object"), "fatal: bad object");
    }

    #[test]
    fn classifies_loading_empty_non_git_and_populated_states() {
        let mut slot = ChangesStateSlot {
            loading: true,
            ..ChangesStateSlot::default()
        };
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::Loading);

        slot.apply_error(
            "/tmp/plain is not a git project, so there is no earlier version to compare with"
                .to_string(),
        );
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::NotGitRepo);

        slot.apply_error("this project has no commits yet.".to_string());
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::NoCommitsYet);

        slot.apply_impact(
            Impact {
                since: "HEAD".to_string(),
                changed: Vec::new(),
                affected: Vec::new(),
                tests: Vec::new(),
            },
            Vec::new(),
        );
        assert_eq!(
            classify_changes_state(&slot),
            ChangesViewKind::EmptyCleanTree
        );

        slot.apply_impact(
            Impact {
                since: "HEAD".to_string(),
                changed: vec![ChangedFile {
                    path: "ui/src/api.ts".to_string(),
                    status: ChangeStatus::Modified,
                    layer: None,
                    in_map: true,
                    symbols: vec![Symbol {
                        id: "ui/src/api.ts#fetchDeck".to_string(),
                        name: "fetchDeck".to_string(),
                    }],
                    whole_file: false,
                    added_lines: 24,
                    deleted_lines: 11,
                    diff_hunks: Vec::new(),
                }],
                affected: Vec::new(),
                tests: Vec::new(),
            },
            Vec::new(),
        );
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::HasChanges);
    }

    #[test]
    fn suggests_language_appropriate_test_commands() {
        let und_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        assert_eq!(
            suggested_test_command(und_root, "crates/core/src/rehearse.rs"),
            "cargo test -p und-core"
        );
        assert_eq!(
            suggested_test_command(und_root, "crates/app-gpui/src/views/changes.rs"),
            "cargo test -p und-app-gpui"
        );
        assert_eq!(
            suggested_test_command(und_root, "src/rehearse.rs"),
            "cargo test rehearse"
        );
        assert_eq!(
            suggested_test_command(und_root, "ui/src/api.test.ts"),
            "npx vitest run ui/src/api.test.ts"
        );
        assert_eq!(
            suggested_test_command(und_root, "tests/test_api.py"),
            "pytest tests/test_api.py"
        );
        assert_eq!(
            suggested_test_command(und_root, "pkg/auth/auth_test.go"),
            "go test ./pkg/auth/..."
        );
    }

    #[test]
    fn suggests_real_cargo_package_name_for_non_und_workspace_crates() {
        let root =
            std::env::temp_dir().join(format!("und-changes-cargo-pkg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("crates/api/src")).unwrap();
        std::fs::write(
            root.join("crates/api/Cargo.toml"),
            "[package]\nname = \"acme-api\" # workspace crate\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        std::fs::create_dir_all(root.join("crates/parser/src")).unwrap();
        std::fs::write(
            root.join("crates/parser/Cargo.toml"),
            "[[bin]]\nname = \"parser-cli\"\n\n[package]\nname = 'parser'\n",
        )
        .unwrap();

        std::fs::create_dir_all(root.join("crates/core/src")).unwrap();
        std::fs::write(
            root.join("crates/core/Cargo.toml"),
            "[package]\nname = \"und-core\"\n",
        )
        .unwrap();

        assert_eq!(
            suggested_test_command(&root, "crates/api/src/lib.rs"),
            "cargo test -p acme-api",
            "folder name differs from [package].name"
        );
        assert_eq!(
            suggested_test_command(&root, "crates/parser/src/lib.rs"),
            "cargo test -p parser",
            "folder name matches [package].name and ignores earlier [[bin]].name"
        );
        assert_eq!(
            suggested_test_command(&root, "crates/core/src/rehearse.rs"),
            "cargo test -p und-core",
            "und's own crates/core resolves from Cargo.toml"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn falls_back_to_cargo_test_when_crate_manifest_missing_or_unparseable() {
        let root =
            std::env::temp_dir().join(format!("und-changes-cargo-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        // Missing Cargo.toml
        std::fs::create_dir_all(root.join("crates/missing/src")).unwrap();

        // Unparseable Cargo.toml
        std::fs::create_dir_all(root.join("crates/broken/src")).unwrap();
        std::fs::write(
            root.join("crates/broken/Cargo.toml"),
            "[package]\nname = \"unclosed\n",
        )
        .unwrap();

        // Only [[bin]] name, no [package].name
        std::fs::create_dir_all(root.join("crates/no_pkg_name/src")).unwrap();
        std::fs::write(
            root.join("crates/no_pkg_name/Cargo.toml"),
            "[package]\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"only-bin\"\n",
        )
        .unwrap();

        // Invalid package name with whitespace/shell characters
        std::fs::create_dir_all(root.join("crates/unsafe_name/src")).unwrap();
        std::fs::write(
            root.join("crates/unsafe_name/Cargo.toml"),
            "[package]\nname = \"bad; echo hi\"\n",
        )
        .unwrap();

        assert_eq!(
            suggested_test_command(&root, "crates/missing/src/lib.rs"),
            "cargo test"
        );
        assert_eq!(
            suggested_test_command(&root, "crates/broken/src/lib.rs"),
            "cargo test"
        );
        assert_eq!(
            suggested_test_command(&root, "crates/no_pkg_name/src/lib.rs"),
            "cargo test"
        );
        assert_eq!(
            suggested_test_command(&root, "crates/unsafe_name/src/lib.rs"),
            "cargo test"
        );
        assert_eq!(
            suggested_test_command(&root, "crates/../outside.rs"),
            "cargo test"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn explain_change_pill_visibility_respects_hunks_cache_agent_and_active_run() {
        use und_core::explain::ChangeExplanation;
        use und_core::impact::{DiffHunk, DiffLine, DiffLineKind};

        let mut impact = Impact {
            since: "HEAD".to_string(),
            changed: vec![ChangedFile {
                path: "src/app.ts".to_string(),
                status: ChangeStatus::Modified,
                layer: None,
                in_map: true,
                symbols: Vec::new(),
                whole_file: false,
                added_lines: 1,
                deleted_lines: 0,
                diff_hunks: Vec::new(),
            }],
            affected: Vec::new(),
            tests: Vec::new(),
        };
        let mut slot = ChangesStateSlot::default();

        // No hunks -> hidden.
        assert!(!should_show_explain_change(true, &impact, &slot, false));

        // Add a hunk -> shown when owned + agent configured + no explanation + no active run.
        impact.changed[0].diff_hunks.push(DiffHunk {
            old_start: 1,
            old_count: 1,
            new_start: 1,
            new_count: 2,
            header: String::new(),
            lines: vec![DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(2),
                text: "const x = 1;".to_string(),
            }],
        });
        assert!(should_show_explain_change(true, &impact, &slot, false));
        // Foreign map or no agent -> hidden.
        assert!(!should_show_explain_change(false, &impact, &slot, false));
        // Active offer/working/failed run -> hidden.
        assert!(!should_show_explain_change(true, &impact, &slot, true));
        // Stored explanation -> hidden.
        slot.explanation = Some(ChangeExplanation {
            summary: "Adds x.".to_string(),
            parts: vec![Some("Defines x.".to_string())],
        });
        assert!(!should_show_explain_change(true, &impact, &slot, false));
    }

    #[test]
    fn changes_list_cache_reuses_entries_and_invalidates_on_editing_change() {
        let index = GraphIndex::new(und_core::model::Graph::default());
        let slot = ChangesStateSlot {
            impact: Some(Impact {
                since: "HEAD".to_string(),
                changed: vec![
                    ChangedFile {
                        path: "src/a.rs".to_string(),
                        status: ChangeStatus::Modified,
                        layer: None,
                        in_map: true,
                        symbols: Vec::new(),
                        whole_file: false,
                        added_lines: 3,
                        deleted_lines: 1,
                        diff_hunks: Vec::new(),
                    },
                    ChangedFile {
                        path: "src/b.rs".to_string(),
                        status: ChangeStatus::Added,
                        layer: None,
                        in_map: true,
                        symbols: Vec::new(),
                        whole_file: false,
                        added_lines: 10,
                        deleted_lines: 0,
                        diff_hunks: Vec::new(),
                    },
                ],
                affected: Vec::new(),
                tests: vec!["crates/core/tests/t.rs".to_string()],
            }),
            ..ChangesStateSlot::default()
        };

        let mut cache = ChangesListCache::new();
        cache.ensure(&index, 1, &slot, &[], None);
        let first_ptr = Rc::as_ptr(&cache.entries());
        assert_eq!(cache.entries().len(), 6);

        // Same inputs -> exact same Rc allocation reused.
        cache.ensure(&index, 1, &slot, &[], None);
        assert_eq!(Rc::as_ptr(&cache.entries()), first_ptr);

        // Active editing list changes -> rebuilds with EDITED_NOW header first.
        cache.ensure(&index, 1, &slot, &["src/a.rs".to_string()], None);
        assert_ne!(Rc::as_ptr(&cache.entries()), first_ptr);
        assert!(matches!(
            cache.entries().first(),
            Some(ChangesListEntry::SectionHeader { name, .. }) if *name == EDITED_NOW
        ));
    }
}
