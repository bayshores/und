//! Headless GPUI and unit tests for the Visual Inspector Lightbox.

#[cfg(test)]
mod suite {
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use gpui::{div, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window};
    use und_core::screens::{ArtifactKind, Source, TableSnapshot};

    use crate::canvas::screens::{LoadedScreen, ScreenImage};
    use crate::theme::ThemeTokens;
    use crate::views::visual_lightbox::table::{format_table_dimensions, TABLE_HEADER_H};
    use crate::views::visual_lightbox::{
        render_visual_lightbox, VisualLightboxActions, VisualLightboxState,
    };

    struct LightboxHost {
        state: VisualLightboxState,
        theme: ThemeTokens,
        next_clicks: Rc<Cell<usize>>,
        jump_clicks: Rc<Cell<usize>>,
        close_clicks: Rc<Cell<usize>>,
    }

    impl Render for LightboxHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let next = Rc::clone(&self.next_clicks);
            let jump = Rc::clone(&self.jump_clicks);
            let close = Rc::clone(&self.close_clicks);
            div().relative().size_full().child(render_visual_lightbox(
                &self.state,
                VisualLightboxActions {
                    on_prev: Rc::new(|_, _| {}),
                    on_next: Rc::new(move |_, _| next.set(next.get() + 1)),
                    on_jump_to_code: Rc::new(move |_, _| jump.set(jump.get() + 1)),
                    on_remove: Some(Rc::new(|_, _| {})),
                    on_close: Rc::new(move |_, _| close.set(close.get() + 1)),
                },
                &self.theme,
            ))
        }
    }

    fn fixture_notebook_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/notebook-ds")
    }

    fn sample_plot_screen() -> LoadedScreen {
        let mut rgba = vec![0u8; 200 * 120 * 4];
        for y in 0..120usize {
            for x in 0..200usize {
                let i = (y * 200 + x) * 4;
                let px_color = if y > 96 || x < 18 {
                    [30, 36, 48, 255]
                } else if (x / 20) % 2 == 0 && y > 40 {
                    [110, 178, 245, 255]
                } else {
                    [244, 246, 250, 255]
                };
                rgba[i..i + 4].copy_from_slice(&px_color);
            }
        }
        LoadedScreen {
            id: 101,
            node: 0,
            fallback_node: Some(0),
            target_id: "analysis.ipynb#explore".to_string(),
            file: "analysis.ipynb".to_string(),
            start_line: Some(1),
            end_line: Some(12),
            function_name: "explore".to_string(),
            place: "analysis.ipynb · cell 4".to_string(),
            kind: ArtifactKind::Plot,
            source: Source::NotebookOutput,
            caption: Some("daily sales by temperature".to_string()),
            cell_ref: Some("cell:3:0".to_string()),
            label: None,
            out_of_date: false,
            image: Some(ScreenImage::from_rgba(200, 120, rgba).expect("valid RGBA")),
            table: None,
        }
    }

    fn sample_table_screen() -> LoadedScreen {
        LoadedScreen {
            id: 102,
            node: 0,
            fallback_node: Some(0),
            target_id: "analysis.ipynb#clean".to_string(),
            file: "analysis.ipynb".to_string(),
            start_line: Some(1),
            end_line: Some(10),
            function_name: "clean".to_string(),
            place: "analysis.ipynb · cell 2".to_string(),
            kind: ArtifactKind::Table,
            source: Source::NotebookOutput,
            caption: Some("cleaned sales preview".to_string()),
            cell_ref: Some("cell:1:0".to_string()),
            label: None,
            out_of_date: false,
            image: None,
            table: Some(TableSnapshot {
                caption: Some("cleaned sales preview".to_string()),
                headers: vec![
                    "date".to_string(),
                    "temp_f".to_string(),
                    "revenue".to_string(),
                    "region".to_string(),
                ],
                rows: vec![
                    vec![
                        "2026-01-01".to_string(),
                        "68.4".to_string(),
                        "$1,420".to_string(),
                        "west".to_string(),
                    ],
                    vec![
                        "2026-01-02".to_string(),
                        "71.0".to_string(),
                        "$1,690".to_string(),
                        "west".to_string(),
                    ],
                    vec![
                        "2026-01-03".to_string(),
                        "64.2".to_string(),
                        "$1,180".to_string(),
                        "north".to_string(),
                    ],
                ],
                total_rows: 120,
                total_cols: 4,
            }),
        }
    }

    #[gpui::test]
    fn lightbox_renders_plot_and_native_dataframe_table_cleanly(cx: &mut TestAppContext) {
        let root = fixture_notebook_root();
        let plot_state = VisualLightboxState::build(&root, &sample_plot_screen(), 0, 2, false);
        assert!(
            plot_state.snippet.is_some(),
            "expected notebook cell snippet extracted from analysis.ipynb"
        );
        assert!(
            !plot_state.can_remove,
            "auto-extracted notebook output should not show Remove"
        );

        let next_clicks = Rc::new(Cell::new(0));
        let jump_clicks = Rc::new(Cell::new(0));
        let close_clicks = Rc::new(Cell::new(0));

        let (window, cx) = cx.add_window_view({
            let next_clicks = Rc::clone(&next_clicks);
            let jump_clicks = Rc::clone(&jump_clicks);
            let close_clicks = Rc::clone(&close_clicks);
            move |_, _| LightboxHost {
                state: plot_state.clone(),
                theme: ThemeTokens::static_noir(),
                next_clicks,
                jump_clicks,
                close_clicks,
            }
        });
        cx.run_until_parked();

        // Plot lightbox mounts image pane, code well, Prev/Next, Jump to code, Close.
        let img_bounds = cx
            .debug_bounds("visual-lightbox-image")
            .expect("image pane rendered");
        assert!(f32::from(img_bounds.size.width) >= 320.0);
        assert!(cx.debug_bounds("visual-lightbox-code").is_some());
        assert!(cx.debug_bounds("visual-lightbox-remove").is_none());

        let next_bounds = cx
            .debug_bounds("visual-lightbox-next")
            .expect("Next pill rendered");
        cx.simulate_click(next_bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(next_clicks.get(), 1);

        let jump_bounds = cx
            .debug_bounds("visual-lightbox-jump")
            .expect("Jump to code pill rendered");
        cx.simulate_click(jump_bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(jump_clicks.get(), 1);

        // Swap to native DataFrame TableSnapshot and verify sticky header + table body render cleanly.
        let mut table_screen = sample_table_screen();
        table_screen.source = Source::Person; // test Remove visibility for user visuals too
        let table_state = VisualLightboxState::build(&root, &table_screen, 1, 2, false);
        assert!(table_state.can_remove);
        window.update(cx, |host, cx| {
            host.state = table_state;
            cx.notify();
        });
        cx.run_until_parked();

        let table_bounds = cx
            .debug_bounds("visual-lightbox-table")
            .expect("native DataFrame table pane rendered");
        let hdr_bounds = cx
            .debug_bounds("visual-lightbox-table-header")
            .expect("sticky table header rendered");
        assert!(f32::from(table_bounds.size.width) >= 400.0);
        assert!((f32::from(hdr_bounds.size.height) - TABLE_HEADER_H).abs() < 1.0);
        assert!(cx.debug_bounds("visual-lightbox-remove").is_some());

        let close_bounds = cx
            .debug_bounds("visual-lightbox-close")
            .expect("Close pill rendered");
        cx.simulate_click(close_bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(close_clicks.get(), 1);
    }

    #[test]
    fn format_table_dimensions_uses_plain_american_english() {
        assert_eq!(format_table_dimensions(1, 1, 1), "1 row by 1 column");
        assert_eq!(format_table_dimensions(10, 10, 4), "10 rows by 4 columns");
        assert_eq!(
            format_table_dimensions(40, 1200, 8),
            "showing 40 of 1200 rows, 8 columns"
        );
    }

    #[gpui::test]
    fn lightbox_code_pane_keeps_function_calls_on_single_line_without_orphan_paren_wrap(
        cx: &mut TestAppContext,
    ) {
        let root = fixture_notebook_root();
        let mut screen = sample_table_screen();
        screen.place = "analysis.ipynb#cell-7".to_string();
        let mut state = VisualLightboxState::build(&root, &screen, 0, 2, false);
        state.snippet = Some(crate::views::visual_lightbox::CodeSnippet {
            first_line: 1,
            document: Rc::new(crate::syntax::highlight_source(
                "analysis.py",
                "    summary = ch.summarize_by_region(cleaned)\n    print(\"Regional sales summary\")\n",
            )),
        });

        let (_window, cx) = cx.add_window_view(move |_, _| LightboxHost {
            state: state.clone(),
            theme: ThemeTokens::static_noir(),
            next_clicks: Rc::new(Cell::new(0)),
            jump_clicks: Rc::new(Cell::new(0)),
            close_clicks: Rc::new(Cell::new(0)),
        });
        cx.run_until_parked();

        let companion = cx
            .debug_bounds("visual-lightbox-companion")
            .expect("companion pane rendered");
        assert!(
            f32::from(companion.size.width) >= 370.0,
            "companion pane must be wide enough for medium calls, got {:.1}px",
            f32::from(companion.size.width)
        );
        let code_box = cx
            .debug_bounds("visual-lightbox-code")
            .expect("code well rendered");
        // Two single-line rows (2 * 18px = 36px) + padding + header (~34px) stay compact
        // with zero orphan-paren line wrapping.
        assert!(
            f32::from(code_box.size.height) < 110.0,
            "2-line code snippet must not soft-wrap onto extra lines, got {:.1}px",
            f32::from(code_box.size.height)
        );
    }

    #[gpui::test]
    fn lightbox_entrance_and_step_animations_honor_motion_setting(cx: &mut TestAppContext) {
        let root = fixture_notebook_root();
        let plot_state = VisualLightboxState::build(&root, &sample_plot_screen(), 0, 2, false);
        let table_state = VisualLightboxState::build(&root, &sample_table_screen(), 1, 2, false);

        for less_motion in [false, true] {
            crate::platform::set_less_motion(less_motion);
            let (window, cx) = cx.add_window_view({
                let plot_state = plot_state.clone();
                move |_, _| LightboxHost {
                    state: plot_state,
                    theme: ThemeTokens::static_noir(),
                    next_clicks: Rc::new(Cell::new(0)),
                    jump_clicks: Rc::new(Cell::new(0)),
                    close_clicks: Rc::new(Cell::new(0)),
                }
            });
            cx.run_until_parked();
            assert!(
                cx.debug_bounds("visual-lightbox-backdrop").is_some(),
                "backdrop must mount (less_motion={less_motion})"
            );
            assert!(
                cx.debug_bounds("visual-lightbox-panel").is_some(),
                "panel must mount (less_motion={less_motion})"
            );
            assert!(
                cx.debug_bounds("visual-lightbox-image").is_some(),
                "image pane must mount (less_motion={less_motion})"
            );

            // Step to Next visual (table) and verify animated content swap mounts cleanly.
            window.update(cx, |host, cx| {
                host.state = table_state.clone();
                cx.notify();
            });
            cx.run_until_parked();
            assert!(
                cx.debug_bounds("visual-lightbox-table").is_some(),
                "table pane must mount after Prev/Next step (less_motion={less_motion})"
            );
        }
        crate::platform::set_less_motion(false);
    }
}
