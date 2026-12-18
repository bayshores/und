//! Shared headless GPUI QA & performance test harness.
//!
//! Provides RAII temporary directories, reusable fixture project builders,
//! deterministic clock/window helpers, and idle-tick assertions shared across
//! `qa/window_flows`, `views/welcome/perf_window_tests`, and `canvas/perf_budgets`.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{px, size, BorrowAppContext, Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use crate::canvas::parts::sample::copy_folder;
use crate::perf_counters;
use crate::state::LaunchOverrides;
use crate::theme::{AppSettings, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
use crate::views::welcome::ShellWindow;
use crate::CloseOverlay;

/// RAII temporary directory with process + atomic sequence suffix so concurrent
/// tests never collide and panics never leak scratch folders.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(prefix: &str, tag: &str) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "und-{prefix}-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create QA scratch directory");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Workspace repository root resolved from `CARGO_MANIFEST_DIR`.
pub(crate) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Disposable copy of a fixture or synthetic project cleaned up automatically on `Drop`.
pub(crate) struct QaFixtureProject {
    dir: TempDir,
}

impl QaFixtureProject {
    /// Copies `fixtures/<fixture_name>`, initializes a one-commit git repo, and
    /// applies a single uncommitted edit so the Changes tab has live diffs.
    pub(crate) fn from_fixture(fixture_name: &str, test_tag: &str) -> Self {
        let dir = TempDir::new("qa-flow", &format!("{test_tag}-{fixture_name}"));
        copy_folder(&repo_root().join("fixtures").join(fixture_name), dir.path());

        let run_git = |args: &[&str]| {
            let status = Command::new("git")
                .args(["-c", "user.name=QA", "-c", "user.email=qa@example.com"])
                .args(args)
                .current_dir(dir.path())
                .output()
                .expect("git must be installed for QA flow tests");
            assert!(status.status.success(), "git {args:?} failed");
        };
        run_git(&["init", "-q"]);
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "Initial fixture"]);

        let candidate = if dir.path().join("src/api.ts").exists() {
            dir.path().join("src/api.ts")
        } else {
            dir.path().join("src/app.ts")
        };
        if let Ok(mut src) = std::fs::read_to_string(&candidate) {
            src.push_str("\nexport const qaFlowMarker = true;\n");
            let _ = std::fs::write(&candidate, src);
        }

        Self { dir }
    }

    /// Builds an explained `fixtures/webapp` copy with canned features (`good.json`),
    /// all canned ways (`way-*.json`), and an optional UI screenshot PNG attached.
    pub(crate) fn explained_webapp(test_tag: &str, with_screenshot: bool) -> Self {
        let project = Self::from_fixture("webapp", test_tag);
        let report = und_core::scan(&und_core::ScanOptions {
            root: project.path().to_path_buf(),
            db_path: None,
            force: true,
        })
        .expect("scan webapp fixture");
        let mut store = und_core::store::Store::open(&report.db_path).expect("open webapp store");
        let repo = repo_root();
        let good = std::fs::read_to_string(repo.join("crates/core/tests/explain/good.json"))
            .expect("read good.json");
        und_core::explain::apply_features(&mut store, &good, "Claude Code")
            .expect("apply canned features");
        for key in [
            "uploading-a-video",
            "looking-at-past-scans",
            "keeping-scans-on-the-server",
        ] {
            let way = std::fs::read_to_string(
                repo.join(format!("crates/core/tests/explain/way-{key}.json")),
            )
            .expect("read canned way");
            und_core::explain::apply_way(&mut store, key, &way).expect("apply canned way");
        }
        if with_screenshot {
            let img = image::RgbaImage::from_fn(320, 200, |x, y| {
                image::Rgba([((x * 255) / 320) as u8, ((y * 255) / 200) as u8, 160, 255])
            });
            let mut png_bytes = Vec::new();
            {
                let mut cursor = std::io::Cursor::new(&mut png_bytes);
                img.write_to(&mut cursor, image::ImageFormat::Png)
                    .expect("encode test screenshot PNG");
            }
            let shelf =
                crate::canvas::screens::app_shelf().expect("app shelf in TestConfigFolder");
            let graph = store.load_graph().expect("load graph");
            let index = und_core::view::GraphIndex::new(graph);
            let target = index
                .nodes()
                .iter()
                .find(|n| {
                    n.path.as_deref() == Some("src/main.tsx")
                        && n.kind == und_core::model::NodeKind::Function
                })
                .or_else(|| {
                    index
                        .nodes()
                        .iter()
                        .find(|n| n.path.as_deref() == Some("src/main.tsx"))
                })
                .expect("src/main.tsx node")
                .id
                .clone();
            und_core::screens::add_visual_bytes(
                &store,
                &shelf,
                &png_bytes,
                &target,
                und_core::screens::AddVisualOptions {
                    source: Some(und_core::screens::Source::Person),
                    kind: und_core::screens::ArtifactKind::UiScreen,
                    caption: Some("upload screen preview"),
                    ..Default::default()
                },
            )
            .expect("attach UI screenshot");
        }
        project
    }

    /// Creates a manifest-less, README-less multi-folder plain repo with colliding
    /// filenames (`alpha/words.c` vs `beta/words.c`, `alpha/helpers.c` vs `beta/helpers.c`).
    pub(crate) fn manifestless_colliding(test_tag: &str) -> Self {
        let dir = TempDir::new("qa-flow", &format!("{test_tag}-plain"));
        let files = [
            (
                "alpha/main.c",
                "#include \"words.h\"\n#include \"helpers.h\"\nint main(void) { return count_words(trim_copy(\"hello world\")); }\n",
            ),
            (
                "alpha/words.c",
                "int count_words(const char *s) { int n = 0; while (*s) { if (*s == ' ') n++; s++; } return n + 1; }\n",
            ),
            (
                "alpha/helpers.c",
                "const char *trim_copy(const char *s) { while (*s == ' ') s++; return s; }\n",
            ),
            (
                "beta/runner.py",
                "from words import tokenize\nfrom helpers import clean\n\ndef run(text):\n    return tokenize(clean(text))\n",
            ),
            (
                "beta/words.c",
                "int longest_word(const char *s) { int best = 0, cur = 0; while (*s) { if (*s == ' ') cur = 0; else if (++cur > best) best = cur; s++; } return best; }\n",
            ),
            (
                "beta/helpers.c",
                "int is_blank(const char *s) { while (*s) { if (*s != ' ') return 0; s++; } return 1; }\n",
            ),
            (
                "beta/words.py",
                "def tokenize(text):\n    return [w for w in text.split(' ') if w]\n",
            ),
            (
                "beta/helpers.py",
                "def clean(text):\n    return text.strip().lower()\n",
            ),
        ];
        for (rel, body) in files {
            let dest = dir.path().join(rel);
            std::fs::create_dir_all(dest.parent().unwrap()).expect("mkdir plain repo");
            std::fs::write(&dest, body).expect("write plain file");
        }
        Self { dir }
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

pub(crate) fn tick_ms(cx: &mut VisualTestContext, ms: u64) {
    cx.update(|window, _| window.refresh());
    cx.executor().advance_clock(Duration::from_millis(ms));
    crate::clock::advance(Duration::from_millis(ms));
    cx.run_until_parked();
}

pub(crate) fn tick(cx: &mut VisualTestContext) {
    tick_ms(cx, 40);
}

pub(crate) fn wait_for_selector(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    for _ in 0..250 {
        if let Some(bounds) = cx.debug_bounds(selector) {
            return bounds;
        }
        tick(cx);
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("selector `{selector}` was never drawn");
}

pub(crate) fn set_theme_and_size(
    cx: &mut VisualTestContext,
    theme_id: ThemeId,
    width: f32,
    height: f32,
) {
    let tokens = ThemeTokens::builtin(&theme_id).expect("built-in theme");
    cx.simulate_resize(size(px(width), px(height)));
    cx.update(|window, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.settings.select_theme(theme_id.clone(), tokens.mode);
            store.active = tokens;
        });
        window.refresh();
    });
    tick(cx);
}

pub(crate) fn simulate_text(cx: &mut VisualTestContext, phrase: &str) {
    for ch in phrase.chars() {
        if ch == ' ' {
            cx.simulate_keystrokes("space");
        } else {
            cx.simulate_keystrokes(&ch.to_string());
        }
    }
    tick(cx);
}

pub(crate) fn init_test_globals(less_motion: bool, cx: &mut TestAppContext) {
    crate::platform::set_less_motion(less_motion);
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion,
            sounds: false,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        cx.set_global(crate::updates::center::UpdateCenter::real());
        crate::register_menus(cx);
        crate::cli_tool::start(cx);
    });
}

pub(crate) fn open_project_window<'a>(
    project_path: &Path,
    less_motion: bool,
    cx: &'a mut TestAppContext,
) -> (Entity<ShellWindow>, &'a mut VisualTestContext) {
    init_test_globals(less_motion, cx);

    let path = project_path.to_path_buf();
    let (window, cx): (Entity<ShellWindow>, &mut VisualTestContext) =
        cx.add_window_view(|w, cx| {
            ShellWindow::new(Some(path), false, LaunchOverrides::default(), w, cx)
        });
    set_theme_and_size(cx, ThemeId::StaticNoir, 1424.0, 838.0);
    for _ in 0..400 {
        if cx.debug_bounds("toolbar-agent-pill").is_some()
            && cx.debug_bounds("open-project-folder-btn").is_none()
        {
            break;
        }
        tick(cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Dismiss Ways In overlay if present so workspace tabs are active.
    cx.update(|window, cx| window.dispatch_action(Box::new(CloseOverlay), cx));
    tick(cx);
    (window, cx)
}

/// Advances both `TestDispatcher` and `crate::clock` with forced refreshes so
/// finite entrance animations settle before measuring idle behavior.
pub(crate) fn settle_entrance_animations(cx: &mut VisualTestContext) {
    for _ in 0..16 {
        tick_ms(cx, 200);
    }
}

/// Advances both clocks for `total` WITHOUT calling `window.refresh()`, so any
/// frame request or root render comes strictly from app-scheduled timers/loops.
pub(crate) fn advance_idle_without_refresh(cx: &mut VisualTestContext, total: Duration) {
    let step = Duration::from_millis(50);
    let mut elapsed = Duration::ZERO;
    while elapsed < total {
        cx.executor().advance_clock(step);
        crate::clock::advance(step);
        cx.run_until_parked();
        elapsed += step;
    }
}

pub(crate) fn assert_zero_idle_for_2s(cx: &mut VisualTestContext, label: &str) {
    // Let any in-flight one-shot timer scheduled before deactivation drain once.
    advance_idle_without_refresh(cx, Duration::from_millis(120));
    perf_counters::reset();
    advance_idle_without_refresh(cx, Duration::from_secs(2));
    let snap = perf_counters::snapshot();
    assert_eq!(
        snap.next_frame_requests, 0,
        "{label}: expected 0 idle next_frame_requests over 2s, got {snap:?}"
    );
    assert_eq!(
        snap.root_renders, 0,
        "{label}: expected 0 idle root_renders over 2s, got {snap:?}"
    );
}
