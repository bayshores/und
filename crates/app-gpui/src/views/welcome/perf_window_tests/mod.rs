//! Gate 3 headless GPUI performance budget tests (issue #606).
//!
//! All tests run 100% headlessly via `#[gpui::test]` (`TestAppContext` /
//! `VisualTestContext`) on tiny synthetic in-memory fixtures with zero `git`
//! subprocesses and zero desktop windows so the entire Gate 3 suite finishes
//! well under the CI budget (`< 2.5s`).

mod idle_budgets;
mod interaction_budgets;

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{px, size, Entity, TestAppContext, VisualTestContext};
use und_core::impact::{AffectedFile, ChangeStatus, ChangedFile, Impact};
use und_core::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};
use und_core::view::GraphIndex;

use super::*;
use crate::canvas::parts::PartsPicture;
use crate::state::{ActiveTab, LaunchOverrides, ProjectState, RepoPreferencesStore};
use crate::theme::{AppSettings, ThemeMode, ThemeStore};

/// Builds a synthetic multi-folder in-memory `Graph` with `file_count` files
/// and layered `Imports` edges so Territory shelves, Stack floors, and Outline
/// rows all populate deterministically without touching disk or running `git`.
fn synthetic_graph(tag: &str, file_count: usize) -> Graph {
    let folders = ["src/app", "src/ui", "src/data", "src/core"];
    let mut nodes = Vec::with_capacity(folders.len() + file_count);
    let mut edges = Vec::with_capacity(file_count * 2);

    for folder in folders {
        nodes.push(Node {
            id: format!("{folder}/"),
            kind: NodeKind::Module,
            subkind: None,
            name: folder.rsplit('/').next().unwrap_or(folder).to_string(),
            path: None,
            start_line: None,
            end_line: None,
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: None,
            body_hash: None,
        });
    }

    let mut file_ids = Vec::with_capacity(file_count);
    for i in 0..file_count {
        let folder = folders[i % folders.len()];
        let id = format!("{folder}/{tag}_{i:03}.rs");
        let name = format!("{tag}_{i:03}.rs");
        nodes.push(Node {
            id: id.clone(),
            kind: NodeKind::File,
            subkind: Some("rust".to_string()),
            name,
            path: Some(id.clone()),
            start_line: Some(1),
            end_line: Some(80),
            parent: Some(format!("{folder}/")),
            exported: true,
            signature: None,
            doc: Some(format!("Synthetic module {i} for headless perf testing.")),
            summary: None,
            loc: Some(80),
            body_hash: None,
        });
        edges.push(Edge {
            src: format!("{folder}/"),
            dst: id.clone(),
            kind: EdgeKind::Contains,
            confidence: Confidence::Exact,
            line: None,
        });
        file_ids.push(id);
    }

    // Add layered import edges so files span multiple Territory shelves and
    // Stack floors (top-level entry points -> middle callers -> shared core).
    for i in 0..file_count {
        if i + 4 < file_count {
            edges.push(Edge {
                src: file_ids[i].clone(),
                dst: file_ids[i + 4].clone(),
                kind: EdgeKind::Imports,
                confidence: Confidence::Exact,
                line: Some(1),
            });
        }
        if i % 3 == 0 && i + 1 < file_count {
            edges.push(Edge {
                src: file_ids[i].clone(),
                dst: file_ids[i + 1].clone(),
                kind: EdgeKind::Imports,
                confidence: Confidence::Exact,
                line: Some(2),
            });
        }
    }

    Graph {
        nodes,
        edges,
        ..Graph::default()
    }
}

/// Builds a synthetic in-memory `Impact` with `changed_count` changed files so
/// Changes virtualization can be verified without calling `git`.
pub(super) fn synthetic_impact(tag: &str, changed_count: usize) -> Impact {
    let folders = ["src/app", "src/ui", "src/data", "src/core"];
    let changed = (0..changed_count)
        .map(|i| {
            let folder = folders[i % folders.len()];
            ChangedFile {
                path: format!("{folder}/{tag}_{i:03}.rs"),
                status: if i % 5 == 0 {
                    ChangeStatus::Added
                } else {
                    ChangeStatus::Modified
                },
                layer: None,
                in_map: true,
                symbols: Vec::new(),
                whole_file: false,
                added_lines: 6,
                deleted_lines: 2,
                diff_hunks: Vec::new(),
            }
        })
        .collect();

    let affected = (0..10)
        .map(|i| AffectedFile {
            path: format!("src/ui/{tag}_{:03}.rs", i + 20),
            layer: None,
            symbols: Vec::new(),
            uses: Vec::new(),
            imports: vec![format!("src/app/{tag}_{i:03}.rs")],
        })
        .collect();

    let tests = (0..8)
        .map(|i| format!("crates/core/tests/{tag}_test_{i}.rs"))
        .collect();

    Impact {
        since: "HEAD".to_string(),
        changed,
        affected,
        tests,
    }
}

/// Opens a headless 1440x900 `ShellWindow` on the Welcome screen with zero disk
/// scans or `git` calls.
pub(super) fn open_shell_window(
    less_motion: bool,
    cx: &mut TestAppContext,
) -> (Entity<ShellWindow>, &mut VisualTestContext) {
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        crate::register_menus(cx);
    });
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
    });
    cx.update(|window, _| window.activate_window());
    cx.simulate_resize(size(px(1440.0), px(900.0)));
    cx.run_until_parked();
    (window, cx)
}

/// Attaches a purely in-memory synthetic `ProjectState` to `ShellWindow`.
pub(super) fn attach_synthetic_project(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    tag: &str,
    file_count: usize,
    parts_picture: Option<PartsPicture>,
    map_flat: bool,
    active_tab: ActiveTab,
) {
    let graph = synthetic_graph(tag, file_count);
    let node_count = graph.nodes.len();
    let edge_count = graph.edges.len();
    let index = Arc::new(GraphIndex::new(graph));
    let overview = index.overview();
    let root = PathBuf::from(format!("/virtual/perf-synth-{tag}"));
    let mut prefs = RepoPreferencesStore::default();
    let overrides = LaunchOverrides {
        initial_tab: Some(active_tab),
        ..LaunchOverrides::default()
    };
    let state = ProjectState::new(
        root.clone(),
        format!("perf-{tag}"),
        index,
        overview,
        node_count,
        edge_count,
        1,
        &mut prefs,
        &overrides,
    );

    window.update(cx, |view, cx| {
        view.parts.open(&root, parts_picture);
        view.map_flat = map_flat;
        view.ways_in = None;
        view.make_yours = None;
        view.agent_screen = None;
        view.parts_code_sheet = false;
        view.cached_proof = None;
        view.cached_diff_proof = None;
        view.changes_list_cache.invalidate();
        view.visual_camera = state.camera;
        view.last_target_camera = state.camera;
        view.camera_tween = None;
        view.snap_territory_camera = false;
        view.welcome_tick_pending = false;
        view.search_caret_pending = false;
        view.prev_tab = active_tab;
        view.project = Some(state);
        cx.notify();
    });
    cx.run_until_parked();
}
