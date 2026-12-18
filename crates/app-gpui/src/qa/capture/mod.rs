//! Layer 2: Opt-in offscreen full-window PNG capture (`--qa-capture <dir>` and
//! `#[ignore] fn qa_capture_all_screens`, gated behind `--features qa-capture`).
//!
//! Strictly obeys the no-desktop-control rule:
//! - On macOS, sets `NSApplicationActivationPolicyProhibited` and boots
//!   `gpui::Application::headless()` so no Dock icon or menu bar switch occurs.
//! - Opens `ShellWindow` with `WindowOptions { show: false, focus: false, .. }`
//!   so no window is ever ordered onto the screen or steals focus.
//! - Intercepts the `CAMetalDrawable` rendered by GPUI's `MetalRenderer` during
//!   offscreen `displayLayer:`, reads back the `BGRA8Unorm` texture pixels via
//!   `MTLTexture::getBytes`, and saves real PNGs.

#[cfg(target_os = "macos")]
mod fixtures;
#[cfg(target_os = "macos")]
mod metal_ffi;

#[cfg(any(test, target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;

/// Single source of truth for every captured shot across runner and verification test.
#[cfg(any(test, target_os = "macos"))]
#[derive(Clone, Copy)]
struct CaptureShot {
    name: &'static str,
    spike: bool,
}

#[cfg(any(test, target_os = "macos"))]
const CAPTURE_SHOTS: &[CaptureShot] = &[
    CaptureShot {
        name: "welcome",
        spike: true,
    },
    CaptureShot {
        name: "ways_in",
        spike: true,
    },
    CaptureShot {
        name: "map",
        spike: true,
    },
    CaptureShot {
        name: "story_step1",
        spike: false,
    },
    CaptureShot {
        name: "story_step4",
        spike: false,
    },
    CaptureShot {
        name: "story_explained",
        spike: true,
    },
    CaptureShot {
        name: "quiz",
        spike: false,
    },
    CaptureShot {
        name: "changes",
        spike: false,
    },
    CaptureShot {
        name: "ask_bar",
        spike: true,
    },
    CaptureShot {
        name: "walkthrough_stage",
        spike: true,
    },
    CaptureShot {
        name: "walkthrough_code",
        spike: true,
    },
    CaptureShot {
        name: "notebook_map",
        spike: true,
    },
    CaptureShot {
        name: "visual_lightbox_table",
        spike: true,
    },
    CaptureShot {
        name: "visual_lightbox_plot",
        spike: true,
    },
    CaptureShot {
        name: "settings_themes",
        spike: true,
    },
    CaptureShot {
        name: "settings_agents",
        spike: true,
    },
    CaptureShot {
        name: "settings_general_top",
        spike: true,
    },
    CaptureShot {
        name: "settings_general_bottom",
        spike: true,
    },
    CaptureShot {
        name: "settings_updates",
        spike: true,
    },
    CaptureShot {
        name: "settings_updates_available",
        spike: true,
    },
    CaptureShot {
        name: "update_notice",
        spike: true,
    },
    CaptureShot {
        name: "projects_popover",
        spike: false,
    },
    CaptureShot {
        name: "search_modal",
        spike: false,
    },
];

#[cfg(any(test, target_os = "macos"))]
fn expected_screen_names(spike_only: bool) -> Vec<&'static str> {
    CAPTURE_SHOTS
        .iter()
        .filter(|shot| !spike_only || shot.spike)
        .map(|shot| shot.name)
        .collect()
}

/// Runs the offscreen QA screenshot capture into `out_dir`.
#[cfg(target_os = "macos")]
pub fn run_cli(out_dir: PathBuf, spike_only: bool) {
    macos::run_offscreen_capture(out_dir, spike_only);
}

#[cfg(not(target_os = "macos"))]
pub fn run_cli(out_dir: PathBuf, _spike_only: bool) {
    eprintln!(
        "qa-capture: offscreen Metal capture is macOS-only (target dir: {}); \
         use `qa_writes_every_picture` for cross-platform SVG/PNG frames.",
        out_dir.display()
    );
}

/// Checks that a PNG exists, decodes cleanly, has non-zero dimensions,
/// and is not a blank uniform frame (non-zero luminance variance).
#[cfg(any(test, target_os = "macos"))]
pub fn verify_non_blank_png(path: &Path) -> Result<(u32, u32, f64), String> {
    let img = image::open(path)
        .map_err(|err| format!("failed to decode {}: {err}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err(format!("{} has zero dimensions ({w}x{h})", path.display()));
    }
    let pixels = img.as_raw();
    let count = (w as usize * h as usize).max(1);
    let stride = (count / 8192).max(1);
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut samples = 0usize;
    for idx in (0..count).step_by(stride) {
        let base = idx * 4;
        let luma = 0.2126 * f64::from(pixels[base])
            + 0.7152 * f64::from(pixels[base + 1])
            + 0.0722 * f64::from(pixels[base + 2]);
        sum += luma;
        sum_sq += luma * luma;
        samples += 1;
    }
    let mean = sum / samples as f64;
    let variance = (sum_sq / samples as f64 - mean * mean).max(0.0);
    if variance < 1.0 {
        return Err(format!(
            "{} appears blank/uniform (mean luma={mean:.2}, variance={variance:.3})",
            path.display()
        ));
    }
    Ok((w, h, variance))
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use gpui::{
        point, px, size, App, AppContext, Application, AsyncApp, BorrowAppContext, Bounds, Context,
        Window, WindowBounds, WindowHandle,
    };

    use super::fixtures::{
        prepare_explained_webapp_copy, prepare_notebook_copy, prepare_webapp_copy, CaptureDir,
    };
    use super::metal_ffi::{
        capture_current_frame, install_metal_drawable_hook, prohibit_activation, send_arrow_key,
        send_scroll_wheel, warmup_draw,
    };
    use super::{expected_screen_names, verify_non_blank_png};
    use crate::assets::UndAssets;
    use crate::state::LaunchOverrides;
    use crate::theme::{AppSettings, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
    use crate::views::settings::SettingsSection;
    use crate::views::welcome::ShellWindow;
    use crate::{CloseOverlay, TabChanges, TabMap, TabQuiz, TabStory, ZoomFit};

    fn set_theme(theme_id: ThemeId, cx: &mut App) {
        let tokens = ThemeTokens::builtin(&theme_id).expect("built-in theme");
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.settings.select_theme(theme_id.clone(), tokens.mode);
            store.active = tokens;
        });
        cx.refresh_windows();
    }

    struct CaptureSession {
        handle: WindowHandle<ShellWindow>,
        out_dir: PathBuf,
        w: f32,
        h: f32,
        size_tag: &'static str,
        theme_tag: &'static str,
        captured: usize,
        failures: Vec<String>,
    }

    impl CaptureSession {
        fn new(handle: WindowHandle<ShellWindow>, out_dir: PathBuf) -> Self {
            Self {
                handle,
                out_dir,
                w: 1424.0,
                h: 838.0,
                size_tag: "1424x838",
                theme_tag: "dark",
                captured: 0,
                failures: Vec::new(),
            }
        }

        async fn wait_ms(&self, cx: &mut AsyncApp, ms: u64) {
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
        }

        async fn set_viewport(
            &mut self,
            cx: &mut AsyncApp,
            w: f32,
            h: f32,
            size_tag: &'static str,
        ) {
            self.w = w;
            self.h = h;
            self.size_tag = size_tag;
            let _ = self.handle.update(cx, |_view, window, _cx| {
                window.resize(size(px(w), px(h)));
                window.refresh();
            });
            self.wait_ms(cx, 40).await;
        }

        fn select_theme(&mut self, cx: &mut AsyncApp, theme_id: &ThemeId, theme_tag: &'static str) {
            self.theme_tag = theme_tag;
            let _ = cx.update(|cx| set_theme(theme_id.clone(), cx));
        }

        async fn snap(&mut self, cx: &mut AsyncApp, screen_name: &str, delay_ms: u64) {
            if delay_ms > 0 {
                self.wait_ms(cx, delay_ms).await;
            }
            let path = self.out_dir.join(format!(
                "{screen_name}-{}-{}.png",
                self.theme_tag, self.size_tag
            ));
            let _ = self
                .handle
                .update(cx, |_view, window, _cx| window.refresh());
            warmup_draw(self.w, self.h);
            std::thread::sleep(Duration::from_millis(20));
            let _ = self
                .handle
                .update(cx, |_view, window, _cx| window.refresh());
            match capture_current_frame(self.w, self.h, &path) {
                Ok((tw, th)) => match verify_non_blank_png(&path) {
                    Ok((_, _, var)) => {
                        eprintln!(
                            "qa-capture: OK {} ({tw}x{th}, var={var:.1})",
                            path.display()
                        );
                        self.captured += 1;
                    }
                    Err(err) => {
                        eprintln!("qa-capture: BLANK {err}");
                        self.failures.push(err);
                    }
                },
                Err(err) => {
                    eprintln!("qa-capture: ERR {err}");
                    self.failures.push(err);
                }
            }
        }

        async fn update_and_snap(
            &mut self,
            cx: &mut AsyncApp,
            screen_name: &str,
            delay_ms: u64,
            f: impl FnOnce(&mut ShellWindow, &mut Window, &mut Context<ShellWindow>),
        ) {
            let _ = self.handle.update(cx, |view, window, cx| {
                f(view, window, cx);
                window.refresh();
            });
            self.snap(cx, screen_name, delay_ms).await;
        }

        async fn load_project(&self, cx: &mut AsyncApp, path: PathBuf, wait_changes: bool) {
            let _ = self.handle.update(cx, |view, _window, cx| {
                view.start_scan(path.clone(), cx);
            });
            let (polls, interval) = if wait_changes { (80, 50) } else { (120, 40) };
            for _ in 0..polls {
                let loaded = self
                    .handle
                    .update(cx, |view, window, cx| {
                        let done = if wait_changes {
                            view.ensure_project_changes_loaded(cx)
                        } else {
                            view.qa_project_ready(&path)
                        };
                        window.refresh();
                        done
                    })
                    .unwrap_or(false);
                if loaded {
                    break;
                }
                self.wait_ms(cx, interval).await;
            }
            let _ = self
                .handle
                .update(cx, |_view, window, _cx| window.refresh());
            self.wait_ms(cx, if wait_changes { 80 } else { 60 }).await;
        }

        async fn dismiss_to_map(&self, cx: &mut AsyncApp) {
            let _ = self.handle.update(cx, |_view, window, cx| {
                window.dispatch_action(Box::new(CloseOverlay), cx);
                window.dispatch_action(Box::new(TabMap), cx);
                window.refresh();
            });
            self.wait_ms(cx, 60).await;
        }

        async fn capture_screen_grid(
            &mut self,
            cx: &mut AsyncApp,
            sizes: &[(f32, f32, &'static str)],
            themes: &[(ThemeId, &'static str)],
            screen_name: &str,
        ) {
            for &(w, h, size_tag) in sizes {
                self.set_viewport(cx, w, h, size_tag).await;
                for (theme_id, theme_tag) in themes {
                    self.select_theme(cx, theme_id, theme_tag);
                    self.update_and_snap(cx, screen_name, 30, |_, _, _| {})
                        .await;
                }
            }
        }

        async fn run_webapp_pass(
            &mut self,
            cx: &mut AsyncApp,
            sizes: &[(f32, f32, &'static str)],
            themes: &[(ThemeId, &'static str)],
            spike_only: bool,
        ) {
            for &(w, h, size_tag) in sizes {
                self.set_viewport(cx, w, h, size_tag).await;
                for (theme_id, theme_tag) in themes {
                    self.select_theme(cx, theme_id, theme_tag);

                    self.update_and_snap(cx, "map", 40, |view, window, cx| {
                        view.close_themes(cx);
                        view.close_projects(cx);
                        view.close_search(window, cx);
                        window.dispatch_action(Box::new(TabMap), cx);
                    })
                    .await;

                    if !spike_only {
                        self.update_and_snap(cx, "story_step1", 40, |_, window, cx| {
                            window.dispatch_action(Box::new(TabStory), cx);
                        })
                        .await;
                        for _ in 0..3 {
                            send_arrow_key(true);
                        }
                        self.update_and_snap(cx, "story_step4", 40, |_, _, _| {})
                            .await;
                        for _ in 0..3 {
                            send_arrow_key(false);
                        }

                        self.update_and_snap(cx, "quiz", 40, |_, window, cx| {
                            window.dispatch_action(Box::new(TabQuiz), cx);
                        })
                        .await;
                        self.update_and_snap(cx, "changes", 260, |_, window, cx| {
                            window.dispatch_action(Box::new(TabChanges), cx);
                        })
                        .await;
                        let _ = self.handle.update(cx, |_, window, cx| {
                            window.dispatch_action(Box::new(TabMap), cx);
                            window.refresh();
                        });
                    }

                    for (section, name) in [
                        (SettingsSection::Themes, "settings_themes"),
                        (SettingsSection::Agents, "settings_agents"),
                        (SettingsSection::General, "settings_general_top"),
                    ] {
                        self.update_and_snap(cx, name, 40, |view, _, cx| {
                            view.open_settings(section, cx);
                        })
                        .await;
                    }
                    for _ in 0..4 {
                        send_scroll_wheel(self.w - 210.0, 240.0, -140);
                    }
                    self.update_and_snap(cx, "settings_general_bottom", 40, |_, _, _| {})
                        .await;
                    let qa_now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    let _ = cx.update(|cx| {
                        cx.update_global::<ThemeStore, _>(|store, _| {
                            store.settings.last_update_check = Some(qa_now);
                        });
                        let center = cx.global_mut::<crate::updates::center::UpdateCenter>();
                        center.phase = crate::updates::center::Phase::UpToDate;
                        center.dismissed = false;
                        center.releases.clear();
                    });
                    self.update_and_snap(cx, "settings_updates", 40, |view, _, cx| {
                        view.open_settings(SettingsSection::Updates, cx);
                    })
                    .await;
                    let next_ver = {
                        let cur = crate::updates::current_version();
                        semver::Version::new(cur.major, cur.minor + 1, 0)
                    };
                    let next_tag = format!("v{next_ver}");
                    let sample_release = crate::updates::release::Release {
                        version: next_ver,
                        tag: next_tag.clone(),
                        prerelease: false,
                        notes: "## What's new\n\n- Built-in Update Manager with collapsible release notes\n- Liquid Glass update notice with one-click What's new\n- Deferred automatic updates wait politely until scans and agents finish\n".to_string(),
                        assets: Vec::new(),
                        page: format!("https://github.com/bayshores/und/releases/tag/{next_tag}"),
                    };
                    let _ = cx.update(|cx| {
                        let center = cx.global_mut::<crate::updates::center::UpdateCenter>();
                        center.releases = vec![sample_release.clone()];
                        center.phase = crate::updates::center::Phase::Available(sample_release);
                        center.dismissed = false;
                    });
                    self.update_and_snap(cx, "settings_updates_available", 40, |_, _, _| {})
                        .await;
                    self.update_and_snap(cx, "update_notice", 40, |view, window, cx| {
                        view.close_themes(cx);
                        window.dispatch_action(Box::new(ZoomFit), cx);
                    })
                    .await;
                    let _ = cx.update(|cx| {
                        let center = cx.global_mut::<crate::updates::center::UpdateCenter>();
                        center.phase = crate::updates::center::Phase::Idle;
                        center.dismissed = false;
                        center.releases.clear();
                    });
                    let _ = self.handle.update(cx, |view, window, cx| {
                        view.close_themes(cx);
                        window.dispatch_action(Box::new(ZoomFit), cx);
                        window.refresh();
                    });

                    if !spike_only {
                        self.update_and_snap(cx, "projects_popover", 40, |view, _, cx| {
                            view.toggle_projects(cx);
                        })
                        .await;
                        let _ = self.handle.update(cx, |view, window, cx| {
                            view.close_projects(cx);
                            window.refresh();
                        });
                        self.update_and_snap(cx, "search_modal", 40, |view, window, cx| {
                            view.open_search(window, cx);
                        })
                        .await;
                        let _ = self.handle.update(cx, |view, window, cx| {
                            view.close_search(window, cx);
                            window.refresh();
                        });
                    }

                    self.update_and_snap(cx, "ask_bar", 40, |view, window, cx| {
                        view.qa_open_ask_bar(
                            Some("how does uploading a video reach the server?"),
                            window,
                            cx,
                        );
                    })
                    .await;
                    let _ = self.handle.update(cx, |view, window, cx| {
                        view.qa_close_ask_bar(window, cx);
                        window.refresh();
                    });
                }
            }
        }

        async fn run_explained_pass(
            &mut self,
            cx: &mut AsyncApp,
            sizes: &[(f32, f32, &'static str)],
            themes: &[(ThemeId, &'static str)],
        ) {
            for &(w, h, size_tag) in sizes {
                self.set_viewport(cx, w, h, size_tag).await;
                for (theme_id, theme_tag) in themes {
                    self.select_theme(cx, theme_id, theme_tag);

                    self.update_and_snap(cx, "story_explained", 50, |view, window, cx| {
                        view.qa_stop_walk(cx);
                        window.dispatch_action(Box::new(TabStory), cx);
                    })
                    .await;
                    self.update_and_snap(cx, "walkthrough_stage", 50, |view, window, cx| {
                        window.dispatch_action(Box::new(TabMap), cx);
                        let _ = view.qa_start_feature_walk(cx);
                        view.qa_set_walk_code(false, cx);
                    })
                    .await;
                    self.update_and_snap(cx, "walkthrough_code", 40, |view, _, cx| {
                        view.qa_set_walk_code(true, cx);
                    })
                    .await;
                    let _ = self.handle.update(cx, |view, window, cx| {
                        view.qa_stop_walk(cx);
                        window.refresh();
                    });
                }
            }
        }

        async fn run_notebook_pass(
            &mut self,
            cx: &mut AsyncApp,
            sizes: &[(f32, f32, &'static str)],
            themes: &[(ThemeId, &'static str)],
        ) {
            for &(w, h, size_tag) in sizes {
                self.set_viewport(cx, w, h, size_tag).await;
                for (theme_id, theme_tag) in themes {
                    self.select_theme(cx, theme_id, theme_tag);

                    self.update_and_snap(cx, "notebook_map", 50, |view, window, cx| {
                        view.qa_close_visual_lightbox(cx);
                        window.dispatch_action(Box::new(TabMap), cx);
                    })
                    .await;

                    for (want_table, name, kind_label) in [
                        (true, "visual_lightbox_table", "native DataFrame table"),
                        (false, "visual_lightbox_plot", "notebook plot"),
                    ] {
                        let opened = self
                            .handle
                            .update(cx, |view, window, cx| {
                                let ok = view.qa_open_visual_lightbox(want_table, cx);
                                window.refresh();
                                ok
                            })
                            .unwrap_or(false);
                        if !opened {
                            self.failures.push(format!(
                                "failed to open {kind_label} lightbox ({theme_tag}-{size_tag})"
                            ));
                        } else {
                            self.snap(cx, name, 40).await;
                        }
                    }

                    let _ = self.handle.update(cx, |view, window, cx| {
                        view.qa_close_visual_lightbox(cx);
                        window.refresh();
                    });
                }
            }
        }

        fn verify_manifest(
            &mut self,
            sizes: &[(f32, f32, &'static str)],
            themes: &[(ThemeId, &'static str)],
            spike_only: bool,
        ) {
            for &(_, _, size_tag) in sizes {
                for &(_, theme_tag) in themes {
                    for screen in expected_screen_names(spike_only) {
                        let name = format!("{screen}-{theme_tag}-{size_tag}.png");
                        if !self.out_dir.join(&name).exists() {
                            self.failures
                                .push(format!("expected capture missing: {name}"));
                        }
                    }
                }
            }
        }
    }

    pub fn run_offscreen_capture(out_dir: PathBuf, spike_only: bool) {
        let started = Instant::now();
        let cfg_dir = CaptureDir::new("cfg").expect("create isolated QA config dir");
        std::env::set_var("UND_SETTINGS_DIR", cfg_dir.path());
        std::fs::create_dir_all(&out_dir)
            .unwrap_or_else(|err| panic!("mkdir {}: {err}", out_dir.display()));

        crate::platform::set_less_motion(true);
        prohibit_activation();
        install_metal_drawable_hook();

        let scratch_dir = CaptureDir::new("fixtures").expect("create QA fixture scratch dir");
        let webapp_root =
            prepare_webapp_copy(scratch_dir.path()).expect("prepare webapp QA fixture");
        let explained_root = prepare_explained_webapp_copy(scratch_dir.path())
            .expect("prepare explained webapp QA fixture");
        let notebook_root = prepare_notebook_copy(scratch_dir.path(), cfg_dir.path())
            .expect("prepare notebook-ds QA fixture");

        let sizes_vec: Vec<(f32, f32, &'static str)> = if spike_only {
            vec![(1424.0, 838.0, "1424x838")]
        } else {
            vec![(1424.0, 838.0, "1424x838"), (1100.0, 720.0, "1100x720")]
        };
        let themes_vec: Vec<(ThemeId, &'static str)> = if spike_only {
            vec![(ThemeId::StaticNoir, "dark")]
        } else {
            vec![
                (ThemeId::StaticNoir, "dark"),
                (ThemeId::CoastalLinen, "light"),
            ]
        };

        Application::headless()
            .with_assets(UndAssets)
            .run(move |cx: &mut App| {
                let _ = crate::assets::load_bundled_fonts(cx);
                let settings = AppSettings {
                    less_motion: true,
                    sounds: false,
                    ..AppSettings::default()
                };
                cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
                cx.set_global(crate::updates::center::UpdateCenter::real());
                crate::register_menus(cx);
                crate::cli_tool::start(cx);

                let first_size = sizes_vec[0];
                let mut opts = crate::platform::window_options(
                    "und",
                    size(px(first_size.0), px(first_size.1)),
                    size(px(760.0), px(540.0)),
                    crate::platform::GlassSupport::Opaque,
                    cx,
                );
                opts.window_bounds = Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(first_size.0), px(first_size.1)),
                )));
                opts.show = false;
                opts.focus = false;
                opts.is_movable = false;
                let handle = cx
                    .open_window(opts, |window, cx| {
                        cx.new(|cx| {
                            ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
                        })
                    })
                    .expect("failed to open offscreen ShellWindow");

                cx.spawn(async move |cx| {
                    let mut session = CaptureSession::new(handle, out_dir);

                    session
                        .capture_screen_grid(cx, &sizes_vec, &themes_vec, "welcome")
                        .await;

                    session.load_project(cx, webapp_root, true).await;
                    session
                        .capture_screen_grid(cx, &sizes_vec, &themes_vec, "ways_in")
                        .await;
                    session.dismiss_to_map(cx).await;
                    session
                        .run_webapp_pass(cx, &sizes_vec, &themes_vec, spike_only)
                        .await;

                    session.load_project(cx, explained_root, false).await;
                    session.dismiss_to_map(cx).await;
                    session
                        .run_explained_pass(cx, &sizes_vec, &themes_vec)
                        .await;

                    session.load_project(cx, notebook_root, false).await;
                    session.dismiss_to_map(cx).await;
                    session.run_notebook_pass(cx, &sizes_vec, &themes_vec).await;

                    session.verify_manifest(&sizes_vec, &themes_vec, spike_only);

                    let captured = session.captured;
                    let failures = std::mem::take(&mut session.failures);
                    // Drop RAII scratch and config directories before quitting GPUI.
                    drop(scratch_dir);
                    drop(cfg_dir);

                    eprintln!(
                        "qa-capture: finished {captured} frames in {:.2}s, {} failures",
                        started.elapsed().as_secs_f64(),
                        failures.len()
                    );
                    if failures.is_empty() {
                        let _ = cx.update(|cx| cx.quit());
                    } else {
                        for err in &failures {
                            eprintln!("  FAIL: {err}");
                        }
                        panic!("qa-capture failed with {} failure(s)", failures.len());
                    }
                })
                .detach();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opt-in offscreen full-window PNG capture across all key screens,
    /// both window sizes (`1424x838`, `1100x720`), and both themes (`dark`, `light`).
    ///
    /// Run with:
    /// ```text
    /// UND_QA_PNG_OUT=/tmp/und-qa-pngs \
    ///   cargo test -p und-app-gpui --features qa-capture qa_capture_all_screens -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore]
    fn qa_capture_all_screens() {
        let Ok(out) = std::env::var("UND_QA_PNG_OUT") else {
            eprintln!("UND_QA_PNG_OUT is not set: nothing to capture");
            return;
        };
        let out_dir = PathBuf::from(out);
        let spike_only = std::env::var_os("UND_QA_SPIKE").is_some();

        let mut cmd = std::process::Command::new(env!("CARGO"));
        cmd.args([
            "run",
            "--quiet",
            "-p",
            "und-app-gpui",
            "--features",
            "qa-capture",
            "--bin",
            "und-gpui",
            "--",
            "--qa-capture",
        ])
        .arg(&out_dir);
        if spike_only {
            cmd.arg("--qa-spike");
        }
        let status = cmd
            .status()
            .expect("failed to launch cargo run und-gpui --qa-capture");
        assert!(
            status.success(),
            "und-gpui --qa-capture exited with {status}"
        );

        let screens = expected_screen_names(spike_only);
        let themes: &[&str] = if spike_only {
            &["dark"]
        } else {
            &["dark", "light"]
        };
        let sizes: &[&str] = if spike_only {
            &["1424x838"]
        } else {
            &["1424x838", "1100x720"]
        };

        for size_tag in sizes {
            for theme_tag in themes {
                for screen in &screens {
                    let name = format!("{screen}-{theme_tag}-{size_tag}.png");
                    let path = out_dir.join(&name);
                    let (w, h, var) = verify_non_blank_png(&path).unwrap_or_else(|e| panic!("{e}"));
                    eprintln!("verified {name}: {w}x{h} (variance={var:.1})");
                }
            }
        }
    }
}
