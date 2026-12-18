use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{point, Bounds, FontWeight};
use und_core::layout_parts::{BlockRef, PartsScene};
use und_core::requests::requests_in_store;
use und_core::screens::{self, ArtifactKind, Shelf, Source, TableSnapshot};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

use super::layout::StackMetrics;
use super::obstacles::search_local_offsets;
use super::picker::PICKER_ROW_STEP;
use super::*;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::sample::copy_folder;
use crate::canvas::parts::{FeaturePicture, PartsPicture};
use crate::canvas::parts_features::{ExplainedMode, Progress};
use crate::canvas::parts_frame::{
    bounds_of, box_outline, build_frame, op_bounds, overlaps, rect_meets_outline, DrawOp,
    FrameInput, Measure, PartsColors, PartsMode, Target, Thing, FIRST_CAMERA,
};
use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
use crate::theme::ThemeTokens;

fn first_block_of(scene: &PartsScene, node: usize) -> Option<BlockRef> {
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                if block.node == node {
                    return Some(BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    });
                }
            }
        }
    }
    None
}

/// Synthesizes a clean decoded RGBA test image (160x100) that looks like a
/// miniature app screen (dark header bar, light page body, accent button).
fn test_screen_image(accent: [u8; 3]) -> ScreenImage {
    let (w, h) = (160u32, 100u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let color = if y < 16 {
                [28, 31, 40, 255]
            } else if y > 72 && x > 102 && x < 146 && y < 88 {
                [accent[0], accent[1], accent[2], 255]
            } else if y > 26 && y < 62 && x > 14 && x < 146 {
                [213, 219, 228, 255]
            } else {
                [230, 234, 240, 255]
            };
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&color);
        }
    }
    ScreenImage::from_rgba(w, h, rgba).expect("synthesized RGBA decodes cleanly")
}

/// Loads the `fixtures/webapp` sample project in a temp directory, scans
/// it, applies the canned three-feature explanation, and returns
/// `(temp_dir, index, store, picture)`.
fn webapp_fixture(tag: &str, arrangement: &str) -> (PathBuf, GraphIndex, Store, PartsPicture) {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = repo.join("fixtures/webapp");
    let dir = std::env::temp_dir().join(format!(
        "und-screens-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = std::fs::remove_dir_all(&dir);
    copy_folder(&fixture, &dir);

    let report = scan(&ScanOptions {
        root: dir.clone(),
        db_path: None,
        force: true,
    })
    .expect("webapp fixture scans");
    let mut store = Store::open(&report.db_path).expect("store opens");
    let answers = repo.join("crates/core/tests/explain");
    let mut good = std::fs::read_to_string(answers.join("good.json")).unwrap();
    if arrangement != "strips" {
        good = good.replace(
            "\"arrangement\": \"strips\"",
            &format!("\"arrangement\": \"{arrangement}\""),
        );
        if !good.contains("\"arrangement\"") {
            good = good.replace(
                "\"recipe\": {",
                &format!("\"recipe\": {{ \"arrangement\": \"{arrangement}\","),
            );
        }
    }
    und_core::explain::apply_features(&mut store, &good, "Claude Code").expect("good.json applies");
    for key in [
        "uploading-a-video",
        "looking-at-past-scans",
        "keeping-scans-on-the-server",
    ] {
        let way_path = answers.join(format!("way-{key}.json"));
        if way_path.is_file() {
            let way = std::fs::read_to_string(&way_path).unwrap();
            let _ = und_core::explain::apply_way(&mut store, key, &way);
        }
    }
    let index = GraphIndex::new(store.load_graph().unwrap());
    let requests = requests_in_store(&index, &store).unwrap();
    let explained = store.explained().unwrap().unwrap();
    let mut picture =
        PartsPicture::of(&index, &requests, "scan-videos", Some(&dir)).expect("exact picture");
    let mut explained_with_look = explained;
    explained_with_look.recipe.arrangement = match arrangement {
        "islands" => und_core::explain::Arrangement::Islands,
        "building" => und_core::explain::Arrangement::Building,
        _ => und_core::explain::Arrangement::Strips,
    };
    picture.features = FeaturePicture::of(
        &index,
        &requests,
        &explained_with_look,
        "scan-videos",
        Some(&dir),
    );
    (dir, index, store, picture)
}

/// Builds three decoded test screenshots bound to three web-app functions
/// present on the `fixtures/webapp` picture (the second marked out of date).
fn three_test_screens(index: &GraphIndex) -> Vec<LoadedScreen> {
    let pick = |name: &str| {
        let (node_idx, node) = index
            .nodes()
            .iter()
            .enumerate()
            .find(|(_, n)| n.name == name)
            .unwrap_or_else(|| panic!("function {name} not in webapp fixture"));
        let path = node.path.clone().unwrap_or_else(|| node.id.clone());
        let place = match node.start_line {
            Some(line) => format!("{path}:{line}"),
            None => path.clone(),
        };
        (
            node_idx,
            index.file_of(node_idx),
            node.id.clone(),
            path,
            node.start_line,
            node.end_line,
            node.name.clone(),
            place,
        )
    };
    let (n1, fb1, id1, f1, sl1, el1, fn1, p1) = pick("start");
    let (n2, fb2, id2, f2, sl2, el2, fn2, p2) = pick("listScans");
    let (n3, fb3, id3, f3, sl3, el3, fn3, p3) = pick("createScan");
    vec![
        LoadedScreen {
            id: 1,
            node: n1,
            fallback_node: fb1,
            target_id: id1,
            file: f1,
            start_line: sl1,
            end_line: el1,
            function_name: fn1,
            place: p1,
            kind: ArtifactKind::UiScreen,
            source: Source::Person,
            caption: None,
            cell_ref: None,
            label: None,
            out_of_date: false,
            image: Some(test_screen_image([140, 192, 250])),
            table: None,
        },
        LoadedScreen {
            id: 2,
            node: n2,
            fallback_node: fb2,
            target_id: id2,
            file: f2,
            start_line: sl2,
            end_line: el2,
            function_name: fn2,
            place: p2,
            kind: ArtifactKind::UiScreen,
            source: Source::Person,
            caption: None,
            cell_ref: None,
            label: None,
            out_of_date: true,
            image: Some(test_screen_image([217, 160, 74])),
            table: None,
        },
        LoadedScreen {
            id: 3,
            node: n3,
            fallback_node: fb3,
            target_id: id3,
            file: f3,
            start_line: sl3,
            end_line: el3,
            function_name: fn3,
            place: p3,
            kind: ArtifactKind::UiScreen,
            source: Source::Person,
            caption: None,
            cell_ref: None,
            label: None,
            out_of_date: false,
            image: Some(test_screen_image([226, 112, 92])),
            table: None,
        },
    ]
}

fn build_screen_frame(
    picture: &PartsPicture,
    by_feature: bool,
    screens: &[LoadedScreen],
    t: f32,
    reduce_motion: bool,
    colors: &PartsColors,
    measure: &dyn Measure,
) -> crate::canvas::parts_frame::Frame {
    let (scene, words, explained) = if by_feature {
        let f = picture.features.as_ref().expect("features present");
        (
            &f.scene,
            &f.words,
            Some(ExplainedMode {
                agent: &f.said.explained.agent,
                words: Some(&f.said),
                progress: Progress::Shown,
            }),
        )
    } else {
        (&picture.scene, &picture.words, None)
    };
    let input = FrameInput {
        scene,
        words,
        camera: FIRST_CAMERA,
        colors,
        size: (1424.0, 838.0),
        t,
        reduce_motion,
        pointer: None,
        press: None,
        follow: [None; 3],
        mode: PartsMode {
            can_follow: picture.first_way().is_some(),
            explained,
            screens,
            ..Default::default()
        },
    };
    build_frame(&input, measure)
}

#[test]
fn screen_image_swaps_rgba_to_bgra_for_gpui_render_image() {
    // Pure red pixel in RGBA: [255, 10, 20, 255] -> BGRA: [20, 10, 255, 255]
    let img = ScreenImage::from_rgba(1, 1, vec![255, 10, 20, 255]).expect("valid 1x1");
    let render = img.render_image();
    assert_eq!(render.as_bytes(0), Some(&[20u8, 10, 255, 255][..]));
    // Round-trip from the PNG bytes keeps the exact same BGRA order.
    let reloaded = ScreenImage::from_png(img.png_bytes().to_vec()).expect("valid PNG");
    assert_eq!(
        reloaded.render_image().as_bytes(0),
        Some(&[20u8, 10, 255, 255][..])
    );
}

#[test]
fn three_screenshots_stand_cleanly_across_all_four_looks() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());

    for (label, arrangement, by_feature) in [
        ("strips", "strips", true),
        ("islands", "islands", true),
        ("building", "building", true),
        ("exact", "strips", false),
    ] {
        let (dir, index, _store, picture) = webapp_fixture(label, arrangement);
        let screens = three_test_screens(&index);
        let frame = build_screen_frame(
            &picture, by_feature, &screens, 30.0, false, &colors, &measure,
        );
        let scene = if by_feature {
            &picture.features.as_ref().unwrap().scene
        } else {
            &picture.scene
        };
        let view = frame.view.expect("frame has view");

        // 1. Headline matches board B7 verbatim.
        let headline: String = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    what: Thing::TopLine,
                    ..
                } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(headline, HEADLINE, "{label}: headline mismatch");

        // 2. Bottom-right local line is drawn in the lower-right quadrant.
        let local_op = frame.ops.iter().find_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                what: Thing::ScreensLocal,
                ..
            } => Some((text.as_str(), *at)),
            _ => None,
        });
        let (local_text, local_at) = local_op.expect("bottom-right local line drawn");
        assert_eq!(local_text, LOCAL_NOTE, "{label}");
        assert!(
            local_at.x > 700.0 && local_at.y > 600.0,
            "{label}: bottom-right note not at bottom right: {local_at:?}"
        );

        // 3. Focused 3D visual hierarchy (> 2 stacks): at rest, 1 lead
        //    screenshot is expanded as a full framed preview card while
        //    all 3 stacks expose clickable `Target::Screen(id)` hits
        //    (1 full card + 2 compact 3D visual pins).
        let images: Vec<(i64, Bounds<f32>)> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Image {
                    bounds,
                    what: Thing::Screen(id),
                    ..
                } => Some((*id, *bounds)),
                _ => None,
            })
            .collect();
        assert_eq!(
            images.len(),
            1,
            "{label}: expected 1 expanded lead screenshot when > 2 stacks exist"
        );
        for screen in &screens {
            assert!(
                frame
                    .hits
                    .iter()
                    .any(|h| h.target == Target::Screen(screen.id)),
                "{label}: missing Target::Screen({}) hit",
                screen.id
            );
        }

        // 4. Collect all blocks and all drawn names for zero-overlap checks.
        let block_hulls: Vec<Vec<Pt>> = scene
            .grounds
            .iter()
            .flat_map(|g| g.slabs.iter())
            .flat_map(|s| s.blocks.iter())
            .map(|b| box_outline(&view, &b.area))
            .collect();
        let name_boxes: Vec<(String, Bounds<f32>)> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    what:
                        Thing::BlockName(_)
                        | Thing::FileName(_)
                        | Thing::GroundName(_)
                        | Thing::FeatureName(_)
                        | Thing::TopLine
                        | Thing::ScreensLocal,
                    ..
                } => Some((text.clone(), op_bounds(op, &measure)?)),
                _ => None,
            })
            .collect();

        // 5. The expanded lead screenshot stands above its block and
        //    overlaps no block, no name, and no pin. Selecting any other
        //    pin expands it cleanly with its callout and out-of-date warning.
        let expanded_ids: Vec<i64> = images.iter().map(|(id, _)| *id).collect();
        let frames: Vec<(i64, Bounds<f32>)> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Rect {
                    bounds,
                    border: Some(_),
                    what: Thing::Screen(id),
                    ..
                } if expanded_ids.contains(id) => Some((*id, *bounds)),
                _ => None,
            })
            .collect();
        assert_eq!(
            frames.len(),
            1,
            "{label}: expected 1 expanded framed screenshot"
        );

        let pins: Vec<(i64, Bounds<f32>)> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Rect {
                    bounds,
                    border: Some(_),
                    what: Thing::Screen(id),
                    ..
                } if !expanded_ids.contains(id) => Some((*id, *bounds)),
                _ => None,
            })
            .collect();
        assert_eq!(pins.len(), 2, "{label}: expected 2 compact 3D visual pins");

        for (id, rect) in &frames {
            let screen = screens.iter().find(|s| s.id == *id).unwrap();
            let block_ref = first_block_of(scene, screen.node).unwrap();
            let block_bounds = bounds_of(&box_outline(&view, &scene.block(block_ref).area));
            assert!(
                rect.origin.y + rect.size.height <= block_bounds.origin.y,
                "{label}: screen {id} bottom ({}) is not above its block top ({})",
                rect.origin.y + rect.size.height,
                block_bounds.origin.y
            );

            for hull in &block_hulls {
                assert!(
                    !rect_meets_outline(rect, hull),
                    "{label}: screen {id} overlaps a block"
                );
            }
            for (name, nb) in &name_boxes {
                assert!(
                    !overlaps(rect, nb, 0.0),
                    "{label}: screen {id} overlaps name `{name}`"
                );
            }
            for (pin_id, pin_rect) in &pins {
                assert!(
                    !overlaps(rect, pin_rect, 0.0),
                    "{label}: expanded screen {id} overlaps compact pin {pin_id}"
                );
            }

            // Every callout text word for this screen also clears blocks,
            // names, and all screenshot frames.
            for op in &frame.ops {
                if matches!(op, DrawOp::Text { what, .. } if *what == Thing::Screen(*id)) {
                    let tb = op_bounds(op, &measure).unwrap();
                    for hull in &block_hulls {
                        assert!(
                            !rect_meets_outline(&tb, hull),
                            "{label}: callout text of screen {id} overlaps a block"
                        );
                    }
                    for (_, sr) in &frames {
                        assert!(
                            !overlaps(&tb, sr, 0.0),
                            "{label}: callout text of screen {id} overlaps a screenshot"
                        );
                    }
                }
            }
        }

        // Selecting each screenshot in turn expands its full preview card,
        // post + leader line, "{fn} runs from this screen", mono file:line,
        // and out-of-date gold warning when stale.
        for screen in &screens {
            let (scene_ref, words_ref) = if by_feature {
                let f = picture.features.as_ref().unwrap();
                (&f.scene, &f.words)
            } else {
                (&picture.scene, &picture.words)
            };
            let sel_frame = build_frame(
                &FrameInput {
                    scene: scene_ref,
                    words: words_ref,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        screens: &screens,
                        selected: Some(Target::Screen(screen.id)),
                        explained: by_feature.then(|| ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&picture.features.as_ref().unwrap().said),
                            progress: Progress::Shown,
                        }),
                        ..Default::default()
                    },
                },
                &measure,
            );
            let id = screen.id;
            assert!(
                sel_frame.ops.iter().any(|op| matches!(
                    op,
                    DrawOp::Image { what, .. } if *what == Thing::Screen(id)
                )),
                "{label}: selecting screen {id} must expand its DrawOp::Image"
            );
            let screen_lines = sel_frame
                .ops
                .iter()
                .filter(|op| matches!(op, DrawOp::Line { what, .. } if *what == Thing::Screen(id)))
                .count();
            assert!(
                screen_lines >= 2,
                "{label}: screen {id} should have post + leader line (found {screen_lines})"
            );
            let screen_words: String = sel_frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, what, .. } if *what == Thing::Screen(id) => {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            let expected_phrase = format!("{} runs from this screen", screen.function_name);
            assert!(
                screen_words.contains(&expected_phrase),
                "{label}: screen {id} missing `{expected_phrase}` in `{screen_words}`"
            );
            let has_mono_place = sel_frame.ops.iter().any(|op| {
                matches!(
                    op,
                    DrawOp::Text { text, mono: true, what, .. }
                        if *what == Thing::Screen(id) && text == &screen.place
                )
            });
            assert!(
                has_mono_place,
                "{label}: screen {id} missing mono `{}`",
                screen.place
            );

            let gold_words: String = sel_frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text, color, what, ..
                    } if *what == Thing::Screen(id)
                        && (color.h - colors.warning.h).abs() < 0.02
                        && color.s > 0.2 =>
                    {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            if screen.out_of_date {
                assert!(
                    gold_words.contains(OUT_OF_DATE_NOTE),
                    "{label}: out-of-date screen {id} missing gold warning (got `{gold_words}`)"
                );
            } else {
                assert!(
                    !gold_words.contains(OUT_OF_DATE_NOTE),
                    "{label}: fresh screen {id} should not show gold warning"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn motion_less_shows_screenshots_immediately_while_motion_rises_them() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let (dir, index, _store, picture) = webapp_fixture("motion", "strips");
    let screens = three_test_screens(&index)[..2].to_vec();

    // Motion: Less at t = 0.0 -> both screenshots at full resting place immediately.
    let instant = build_screen_frame(&picture, true, &screens, 0.0, true, &colors, &measure);
    let rested = build_screen_frame(&picture, true, &screens, 30.0, false, &colors, &measure);

    let image_pos = |frame: &crate::canvas::parts_frame::Frame| -> Vec<(i64, f32, f32)> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Image {
                    bounds,
                    alpha,
                    what: Thing::Screen(id),
                    ..
                } => Some((*id, bounds.origin.y, *alpha)),
                _ => None,
            })
            .collect()
    };
    let instant_imgs = image_pos(&instant);
    let rested_imgs = image_pos(&rested);
    assert_eq!(instant_imgs.len(), 2);
    assert_eq!(instant_imgs, rested_imgs);
    assert!(instant_imgs.iter().all(|(_, _, a)| (*a - 1.0).abs() < 1e-3));

    // Normal motion: at t = 0.0 no screenshots yet; mid-rise they are lower than rest.
    let early = build_screen_frame(&picture, true, &screens, 0.0, false, &colors, &measure);
    assert!(image_pos(&early).is_empty());

    let rising = build_screen_frame(
        &picture,
        true,
        &screens,
        SCREEN_RISE_START + 0.12,
        false,
        &colors,
        &measure,
    );
    let rising_imgs = image_pos(&rising);
    assert!(!rising_imgs.is_empty(), "first screenshot should be rising");
    let (first_id, rising_y, _) = rising_imgs[0];
    let (_, rested_y, _) = rested_imgs
        .iter()
        .copied()
        .find(|(id, _, _)| *id == first_id)
        .unwrap();
    assert!(
        rising_y > rested_y + 1.0,
        "rising screenshot ({rising_y}) should start below resting y ({rested_y})"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unloadable_image_is_skipped_and_nothing_else_changes() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let (dir, index, store, picture) = webapp_fixture("corrupt", "strips");

    let shelf_dir = dir.join("shelf");
    let shelf = Shelf::at(&shelf_dir);
    let start_node = index
        .nodes()
        .iter()
        .find(|n| n.name == "start")
        .expect("start function");
    let valid = test_screen_image([140, 192, 250]);
    let added = screens::add_bytes(
        &store,
        &shelf,
        valid.png_bytes(),
        &start_node.id,
        Source::Person,
        None,
    )
    .expect("valid screenshot added");

    // Corrupt the stored PNG file on disk.
    std::fs::write(&added.image, b"not a valid png at all").unwrap();

    let loaded = load_screens(&index, &store, &shelf);
    assert!(
        loaded.is_empty(),
        "corrupt screenshot must be silently omitted"
    );

    // Picture with the unloadable screenshot produces the exact same ops as
    // a picture with no screenshots at all.
    let with_corrupt = build_screen_frame(&picture, true, &loaded, 30.0, true, &colors, &measure);
    let baseline = build_screen_frame(&picture, true, &[], 30.0, true, &colors, &measure);
    assert_eq!(with_corrupt.ops.len(), baseline.ops.len());
    let texts_of = |frame: &crate::canvas::parts_frame::Frame| -> Vec<String> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(texts_of(&with_corrupt), texts_of(&baseline));

    // Corrupt bytes directly passed to ScreenImage::from_png also return None.
    assert!(ScreenImage::from_png(b"garbage".to_vec()).is_none());
    assert!(ScreenImage::from_png(b"\x89PNG\r\n\x1a\ntruncated".to_vec()).is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn foreign_map_skips_loading_screenshots() {
    let (dir, index, store, _) = webapp_fixture("foreign", "strips");
    let shelf_dir = dir.join("shelf");
    let shelf = Shelf::at(&shelf_dir);
    let start_node = index
        .nodes()
        .iter()
        .find(|n| n.name == "start")
        .expect("start function");
    let valid = test_screen_image([140, 192, 250]);
    screens::add_bytes(
        &store,
        &shelf,
        valid.png_bytes(),
        &start_node.id,
        Source::Person,
        None,
    )
    .expect("screenshot stored on own map");
    assert_eq!(load_screens(&index, &store, &shelf).len(), 1);

    // Open the same map with a different person's key so it reads as someone else's.
    let db_path = store.path().to_path_buf();
    drop(store);
    let foreign_store = Store::open_as(&db_path, &und_core::trust::PersonKey::random()).unwrap();
    assert!(!foreign_store.is_mine());
    assert!(
        load_screens(&index, &foreign_store, &shelf).is_empty(),
        "foreign maps must not load screenshots"
    );
    let err = screens::add_bytes(
        &foreign_store,
        &shelf,
        valid.png_bytes(),
        &start_node.id,
        Source::Person,
        None,
    )
    .expect_err("adding to a foreign map must fail with NotYours");
    assert!(
        err.downcast_ref::<und_core::trust::NotYours>().is_some(),
        "expected trust::NotYours, got {err:#}"
    );
    if let Some(foreign_picture) = PartsPicture::from_store_with_shelf(
        &index,
        &foreign_store,
        "scan-videos",
        &dir,
        Some(&shelf),
    ) {
        assert!(
            foreign_picture.screens.is_empty(),
            "PartsPicture::from_store_with_shelf must skip screenshots on foreign maps"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn from_store_with_shelf_loads_and_detects_out_of_date_screenshots() {
    let (dir, index, store, _) = webapp_fixture("from-store", "strips");
    let shelf_dir = dir.join("shelf");
    let shelf = Shelf::at(&shelf_dir);
    let start_node = index
        .nodes()
        .iter()
        .find(|n| n.name == "start")
        .expect("start function");
    let valid = test_screen_image([140, 192, 250]);
    screens::add_bytes(
        &store,
        &shelf,
        valid.png_bytes(),
        &start_node.id,
        Source::Person,
        None,
    )
    .expect("screenshot stored");

    let pic_fresh =
        PartsPicture::from_store_with_shelf(&index, &store, "scan-videos", &dir, Some(&shelf))
            .expect("picture builds");
    assert_eq!(pic_fresh.screens.len(), 1);
    assert!(!pic_fresh.screens[0].out_of_date);

    // Modify src/main.tsx and rescan so the stored file_hash becomes stale.
    let main_tsx = dir.join("src/main.tsx");
    let mut src = std::fs::read_to_string(&main_tsx).unwrap();
    src.push_str("\n// touched after screenshot\n");
    std::fs::write(&main_tsx, src).unwrap();
    drop(store);

    let report = scan(&ScanOptions {
        root: dir.clone(),
        db_path: None,
        force: true,
    })
    .expect("rescan succeeds");
    let store2 = Store::open(&report.db_path).unwrap();
    let index2 = GraphIndex::new(store2.load_graph().unwrap());
    let pic_stale =
        PartsPicture::from_store_with_shelf(&index2, &store2, "scan-videos", &dir, Some(&shelf))
            .expect("picture builds after rescan");
    assert_eq!(pic_stale.screens.len(), 1);
    assert!(
        pic_stale.screens[0].out_of_date,
        "screenshot should be marked out of date after its file changes"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn svg_embeds_png_data_uri_for_draw_op_image() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (dir, index, _store, picture) = webapp_fixture("svg-embed", "strips");
    let screens = three_test_screens(&index)[..2].to_vec();
    let frame = build_screen_frame(&picture, true, &screens, 30.0, true, &colors, &measure);
    let svg = to_svg(&frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
    assert_eq!(
        svg.matches("href=\"data:image/png;base64,").count(),
        2,
        "SVG must embed expanded PNGs as base64 data URIs"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pending_candidates_suggests_first_web_app_stop_on_b3_and_start_on_exact() {
    let (dir, index, _store, picture) = webapp_fixture("pending-suggest", "strips");

    let (b3_cands, b3_idx) = pending_candidates(&index, &picture, true).expect("B3 candidates");
    assert!(b3_cands.len() >= 3);
    assert_eq!(
        b3_cands[b3_idx].function_name, "start",
        "B3 must suggest the first web-app stop of the lead feature"
    );

    let (exact_cands, exact_idx) =
        pending_candidates(&index, &picture, false).expect("exact candidates");
    assert!(exact_cands.len() >= 3);
    assert_eq!(
        exact_cands[exact_idx].function_name, "start",
        "exact picture must suggest the first starting block"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pending_screen_frame_highlights_block_with_callout_and_keep_cancel_buttons() {
    use crate::canvas::parts_frame::ActionKey;

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (dir, index, _store, picture) = webapp_fixture("pending-frame", "strips");
    let (cands, chosen) = pending_candidates(&index, &picture, true).unwrap();
    let pending = PendingScreen {
        source: PendingSource::Bytes(Vec::new()),
        candidates: cands,
        chosen,
    };
    let features = picture.features.as_ref().unwrap();
    let frame = build_frame(
        &FrameInput {
            scene: &features.scene,
            words: &features.words,
            camera: FIRST_CAMERA,
            size: (1424.0, 838.0),
            colors: &colors,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                explained: Some(ExplainedMode {
                    agent: "Claude Code",
                    words: Some(&features.said),
                    progress: Progress::Shown,
                }),
                pending_screen: pending.as_view(),
                ..PartsMode::default()
            },
        },
        &measure,
    );

    let headline: String = frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                what: Thing::TopLine,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(headline, PENDING_HEADLINE);

    assert!(frame.ops.iter().any(|op| matches!(
        op,
        DrawOp::Ring {
            what: Thing::PendingScreen,
            ..
        }
    )));
    let callout: String = frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                what: Thing::PendingScreen,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        callout.contains("this screen comes from start"),
        "{callout}"
    );
    assert!(callout.contains(PENDING_HINT), "{callout}");
    // Plain lowercase sentences never list key names.
    assert!(
        !callout.contains("Enter") && !callout.contains("Esc"),
        "{callout}"
    );

    assert!(frame
        .hits
        .iter()
        .any(|h| h.target == Target::Key(ActionKey::KeepScreen)));
    assert!(frame
        .hits
        .iter()
        .any(|h| h.target == Target::Key(ActionKey::CancelScreen)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn screen_warning_renders_in_warning_color_next_to_row() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (dir, _index, _store, picture) = webapp_fixture("screen-warning", "strips");
    let features = picture.features.as_ref().unwrap();
    let msg = "logo.svg is not a PNG, JPEG or WebP image, so und did not add it";
    let frame = build_frame(
        &FrameInput {
            scene: &features.scene,
            words: &features.words,
            camera: FIRST_CAMERA,
            size: (1424.0, 838.0),
            colors: &colors,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                explained: Some(ExplainedMode {
                    agent: "Claude Code",
                    words: Some(&features.said),
                    progress: Progress::Shown,
                }),
                screen_warning: Some(msg),
                ..PartsMode::default()
            },
        },
        &measure,
    );

    let warning_ops: Vec<_> = frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                color,
                what: Thing::ScreenWarning,
                ..
            } => Some((text.as_str(), *color)),
            _ => None,
        })
        .collect();
    assert!(
        !warning_ops.is_empty(),
        "expected Thing::ScreenWarning text"
    );
    let joined: String = warning_ops
        .iter()
        .map(|(t, _)| *t)
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(joined, msg);
    for (_, color) in warning_ops {
        assert_eq!(
            gpui::Hsla { a: 1.0, ..color },
            colors.warning,
            "refusal sentence must use theme warning color"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn candidate_picker_frame_aligns_paths_and_buttons_clear_of_picture() {
    use crate::canvas::parts_frame::ActionKey;

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (dir, _index, _store, picture) = webapp_fixture("cand-picker-frame", "strips");
    let features = picture.features.as_ref().unwrap();

    let picker = CandidatePicker::from_paths(
        &dir,
        vec![
            dir.join("assets/preview.png"),
            dir.join("docs/screenshot.png"),
            dir.join("docs/mobile-screen.webp"),
        ],
    )
    .expect("picker with 3 candidates");

    let frame = build_frame(
        &FrameInput {
            scene: &features.scene,
            words: &features.words,
            camera: FIRST_CAMERA,
            size: (1424.0, 838.0),
            colors: &colors,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                explained: Some(ExplainedMode {
                    agent: "Claude Code",
                    words: Some(&features.said),
                    progress: Progress::Shown,
                }),
                candidate_picker: Some(picker.as_view()),
                ..PartsMode::default()
            },
        },
        &measure,
    );

    let headline: String = frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                what: Thing::TopLine,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(headline, CANDIDATES_HEADLINE);

    let rows: Vec<(usize, &str, Pt, FontWeight)> = frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                weight,
                what: Thing::ScreenCandidate(idx),
                ..
            } => Some((*idx, text.as_str(), *at, *weight)),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].1, "assets/preview.png");
    assert_eq!(rows[1].1, "docs/screenshot.png");
    assert_eq!(rows[2].1, "docs/mobile-screen.webp");
    // Shared left edge and equal vertical gaps.
    assert!((rows[0].2.x - rows[1].2.x).abs() < 0.01);
    assert!((rows[1].2.x - rows[2].2.x).abs() < 0.01);
    assert!((rows[1].2.y - rows[0].2.y - PICKER_ROW_STEP).abs() < 0.01);
    assert!((rows[2].2.y - rows[1].2.y - PICKER_ROW_STEP).abs() < 0.01);
    assert_eq!(rows[0].3, FontWeight::BOLD);
    assert_eq!(rows[1].3, FontWeight::NORMAL);

    // Clickable candidate hits and glass action buttons.
    for idx in 0..3 {
        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::ScreenCandidate(idx)));
    }
    assert!(frame
        .hits
        .iter()
        .any(|h| h.target == Target::Key(ActionKey::PickScreenCandidate)));
    assert!(frame
        .hits
        .iter()
        .any(|h| h.target == Target::Key(ActionKey::ChooseScreenFile)));
    assert!(frame
        .hits
        .iter()
        .any(|h| h.target == Target::Key(ActionKey::CancelScreen)));

    // Candidate rows never overlap drawn blocks or action buttons.
    let cand_boxes: Vec<Bounds<f32>> = frame
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::ScreenCandidate(_)))
        .map(|h| h.area)
        .collect();
    let button_boxes: Vec<Bounds<f32>> = frame
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::Key(_)))
        .map(|h| h.area)
        .collect();
    for cb in &cand_boxes {
        for bb in &button_boxes {
            assert!(!overlaps(cb, bb, 0.0), "candidate overlaps button");
        }
    }
    if let Some(view) = frame.view {
        for g in &features.scene.grounds {
            for s in &g.slabs {
                for b in &s.blocks {
                    let hull = box_outline(&view, &b.area);
                    for cb in &cand_boxes {
                        assert!(
                            !rect_meets_outline(cb, &hull),
                            "candidate row must stay clear of 3D picture blocks"
                        );
                    }
                }
            }
        }
    }

    // Empty list returns None; 20 candidates stay within bounds and scroll cleanly.
    assert!(CandidatePicker::from_paths(&dir, Vec::new()).is_none());
    let twenty_paths: Vec<PathBuf> = (0..20)
        .map(|i| dir.join(format!("docs/screen-{i:02}.png")))
        .collect();
    let mut twenty = CandidatePicker::from_paths(&dir, twenty_paths).unwrap();
    twenty.chosen = 19;
    let twenty_frame = build_frame(
        &FrameInput {
            scene: &features.scene,
            words: &features.words,
            camera: FIRST_CAMERA,
            size: (1280.0, 520.0),
            colors: &colors,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                explained: Some(ExplainedMode {
                    agent: "Claude Code",
                    words: Some(&features.said),
                    progress: Progress::Shown,
                }),
                candidate_picker: Some(twenty.as_view()),
                ..PartsMode::default()
            },
        },
        &measure,
    );
    assert!(
        twenty_frame
            .hits
            .iter()
            .any(|h| h.target == Target::ScreenCandidate(19)),
        "chosen 20th candidate must remain visible in scrolled window"
    );
    let twenty_buttons: Vec<Bounds<f32>> = twenty_frame
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::Key(_)))
        .map(|h| h.area)
        .collect();
    for hit in twenty_frame
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::ScreenCandidate(_)))
    {
        for bb in &twenty_buttons {
            assert!(
                !overlaps(&hit.area, bb, 0.0),
                "scrolled candidates must stay clear of action row"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes SVG check pictures of the add step with project candidates
/// into `UND_PARTS_OUT/screen-candidates` (board B7, #286).
/// Run manually with:
/// `UND_PARTS_OUT=/tmp/und-screen-candidates cargo test -p und-app-gpui candidate_picker_svg_writes_stills -- --ignored`
#[test]
#[ignore]
fn candidate_picker_svg_writes_stills() {
    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out_dir = PathBuf::from(&out).join("screen-candidates");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (dir, index, _store, picture) = webapp_fixture("cand-svg", "strips");
    let features = picture.features.as_ref().unwrap();
    let (cands, chosen) = pending_candidates(&index, &picture, true).unwrap();

    let base_explained = || {
        Some(ExplainedMode {
            agent: "Claude Code",
            words: Some(&features.said),
            progress: Progress::Shown,
        })
    };
    let render = |mode: PartsMode<'_>, pointer: Option<Pt>| {
        let f = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                size: (1424.0, 838.0),
                colors: &colors,
                t: 30.0,
                reduce_motion: true,
                pointer,
                press: None,
                follow: [None; 3],
                mode,
            },
            &measure,
        );
        to_svg(&f.ops, 1424.0, 838.0, colors.canvas, &fonts)
    };

    let mut picker = CandidatePicker::from_paths(
        &dir,
        vec![
            dir.join("assets/home-preview.png"),
            dir.join("docs/screenshot.png"),
            dir.join("docs/upload-screen.png"),
        ],
    )
    .unwrap();

    let first = render(
        PartsMode {
            explained: base_explained(),
            candidate_picker: Some(picker.as_view()),
            ..PartsMode::default()
        },
        None,
    );
    std::fs::write(out_dir.join("01-candidates.svg"), &first).unwrap();

    picker.chosen = 1;
    let second = render(
        PartsMode {
            explained: base_explained(),
            candidate_picker: Some(picker.as_view()),
            ..PartsMode::default()
        },
        None,
    );
    std::fs::write(out_dir.join("02-candidates-selected-second.svg"), &second).unwrap();

    let pending = PendingScreen {
        source: PendingSource::ProjectFile(picker.candidates[1].path.clone()),
        candidates: cands,
        chosen,
    };
    let point_at_code = render(
        PartsMode {
            explained: base_explained(),
            pending_screen: pending.as_view(),
            ..PartsMode::default()
        },
        None,
    );
    std::fs::write(
        out_dir.join("03-candidate-point-at-code.svg"),
        &point_at_code,
    )
    .unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes SVG check pictures and 30 fps clip frames for `add-screen.mp4`
/// into `UND_PARTS_OUT/add-screen` (board B7, #285).
/// Run manually with:
/// `UND_PARTS_OUT=/tmp/und-add-screen cargo test -p und-app-gpui add_screen_svg_writes_stills_and_clip -- --ignored`
#[test]
#[ignore]
fn add_screen_svg_writes_stills_and_clip() {
    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out_dir = PathBuf::from(&out).join("add-screen");
    let frames_dir = out_dir.join("clip-frames");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&frames_dir).unwrap();

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (dir, index, _store, picture) = webapp_fixture("add-screen-svg", "strips");
    let features = picture.features.as_ref().unwrap();
    let (cands, chosen) = pending_candidates(&index, &picture, true).unwrap();
    let screens = three_test_screens(&index);

    let render_mode = |mode: PartsMode<'_>, t: f32, rm: bool| {
        let f = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                size: (1424.0, 838.0),
                colors: &colors,
                t,
                reduce_motion: rm,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode,
            },
            &measure,
        );
        to_svg(&f.ops, 1424.0, 838.0, colors.canvas, &fonts)
    };
    let base_explained = || {
        Some(ExplainedMode {
            agent: "Claude Code",
            words: Some(&features.said),
            progress: Progress::Shown,
        })
    };

    // 1. Before screenshot: B3 with "Add a screenshot" 4th button.
    let before = render_mode(
        PartsMode {
            explained: base_explained(),
            ..PartsMode::default()
        },
        30.0,
        true,
    );
    std::fs::write(out_dir.join("01-before.svg"), &before).unwrap();

    // 2. Point-at-code mode on suggested block (`start`).
    let pending_first = PendingScreen {
        source: PendingSource::Bytes(Vec::new()),
        candidates: cands.clone(),
        chosen,
    };
    let suggest = render_mode(
        PartsMode {
            explained: base_explained(),
            pending_screen: pending_first.as_view(),
            ..PartsMode::default()
        },
        30.0,
        true,
    );
    std::fs::write(out_dir.join("02-suggest.svg"), &suggest).unwrap();

    // 3. Arrow moved to next block.
    let next_idx = (chosen + 1) % cands.len();
    let pending_next = PendingScreen {
        source: PendingSource::Bytes(Vec::new()),
        candidates: cands,
        chosen: next_idx,
    };
    let moved = render_mode(
        PartsMode {
            explained: base_explained(),
            pending_screen: pending_next.as_view(),
            ..PartsMode::default()
        },
        30.0,
        true,
    );
    std::fs::write(out_dir.join("03-moved.svg"), &moved).unwrap();

    // 4. Kept screenshot standing on its post.
    let one_screen = &screens[..1];
    let kept = render_mode(
        PartsMode {
            explained: base_explained(),
            screens: one_screen,
            ..PartsMode::default()
        },
        30.0,
        true,
    );
    std::fs::write(out_dir.join("04-kept.svg"), &kept).unwrap();

    // 5. Selected screenshot showing Remove button.
    let selected = render_mode(
        PartsMode {
            explained: base_explained(),
            screens: one_screen,
            selected: Some(Target::Screen(one_screen[0].id)),
            ..PartsMode::default()
        },
        30.0,
        true,
    );
    std::fs::write(out_dir.join("05-selected.svg"), &selected).unwrap();

    // 6. Refused image warning next to row.
    let refused = render_mode(
        PartsMode {
            explained: base_explained(),
            screen_warning: Some(
                "logo.svg is not a PNG, JPEG or WebP image, so und did not add it",
            ),
            ..PartsMode::default()
        },
        30.0,
        true,
    );
    std::fs::write(out_dir.join("06-refused.svg"), &refused).unwrap();

    // Short 30 fps clip sequence: before -> suggest -> moved -> rising kept screenshot.
    let mut frame_idx = 0usize;
    for svg in [&before, &suggest, &moved] {
        for _ in 0..20 {
            std::fs::write(frames_dir.join(format!("f{frame_idx:04}.svg")), svg).unwrap();
            frame_idx += 1;
        }
    }
    for i in 0..36 {
        let t = SCREEN_RISE_START + (i as f32 / 30.0);
        let svg = render_mode(
            PartsMode {
                explained: base_explained(),
                screens: one_screen,
                ..PartsMode::default()
            },
            t,
            false,
        );
        std::fs::write(frames_dir.join(format!("f{frame_idx:04}.svg")), svg).unwrap();
        frame_idx += 1;
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes SVG check pictures (strips, islands, building, exact, motion-less)
/// and 30 fps animation frames for `screens.mp4` into `UND_PARTS_OUT/screens`.
/// Run manually with:
/// `UND_PARTS_OUT=/tmp/und-screens cargo test -p und-app-gpui screens_svg_writes_stills_and_clip -- --ignored`
#[test]
#[ignore]
fn screens_svg_writes_stills_and_clip() {
    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out_dir = PathBuf::from(&out).join("screens");
    let frames_dir = out_dir.join("clip-frames");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&frames_dir).unwrap();

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);

    for (label, arrangement, by_feature) in [
        ("strips", "strips", true),
        ("islands", "islands", true),
        ("building", "building", true),
        ("exact", "strips", false),
    ] {
        let (dir, index, _store, picture) = webapp_fixture(label, arrangement);
        let screens = three_test_screens(&index);
        let frame = build_screen_frame(
            &picture, by_feature, &screens, 30.0, false, &colors, &measure,
        );
        let svg = to_svg(&frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
        std::fs::write(out_dir.join(format!("{label}.svg")), svg).unwrap();

        if label == "strips" {
            let less = build_screen_frame(&picture, true, &screens, 0.0, true, &colors, &measure);
            let less_svg = to_svg(&less.ops, 1424.0, 838.0, colors.canvas, &fonts);
            std::fs::write(out_dir.join("strips-motion-less.svg"), less_svg).unwrap();

            const FPS: f32 = 30.0;
            let total = (3.6 * FPS) as usize;
            for i in 0..total {
                let t = i as f32 / FPS;
                let f = build_screen_frame(&picture, true, &screens, t, false, &colors, &measure);
                let svg = to_svg(&f.ops, 1424.0, 838.0, colors.canvas, &fonts);
                std::fs::write(frames_dir.join(format!("f{i:04}.svg")), svg).unwrap();
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn notebook_ds_fixture(tag: &str) -> (PathBuf, GraphIndex, Store, Shelf, PartsPicture) {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = repo.join("fixtures/notebook-ds");
    let dir = std::env::temp_dir().join(format!(
        "und-notebook-ds-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let project_dir = dir.join("project");
    let shelf_dir = dir.join("shelf");
    copy_folder(&fixture, &project_dir);
    let shelf = Shelf::at(&shelf_dir);
    let report = und_core::scan::scan_with_shelf(
        &ScanOptions {
            root: project_dir.clone(),
            db_path: None,
            force: true,
        },
        &shelf,
    )
    .expect("scan notebook-ds fixture with shelf");
    let store = Store::open(&report.db_path).expect("open notebook-ds store");
    let graph = store.load_graph().expect("load notebook-ds graph");
    let index = GraphIndex::new(graph);
    let picture = PartsPicture::from_store_with_shelf(
        &index,
        &store,
        "notebook-ds",
        &project_dir,
        Some(&shelf),
    )
    .expect("notebook-ds parts picture");
    (dir, index, store, shelf, picture)
}

#[test]
fn notebook_ds_auto_loads_plots_and_native_tables_into_3d_scene() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());

    let (dir, index, _store, _shelf, picture) = notebook_ds_fixture("auto-load");
    let project_dir = dir.join("project");

    // 1. Auto-loaded without needing `explained`: both Plot and native Table exist.
    assert!(picture.features.is_none());
    let plots: Vec<&LoadedScreen> = picture
        .screens
        .iter()
        .filter(|s| s.kind == ArtifactKind::Plot)
        .collect();
    let tables: Vec<&LoadedScreen> = picture.screens.iter().filter(|s| s.is_table()).collect();
    assert!(
        !plots.is_empty(),
        "expected auto-extracted notebook PNG plot in picture.screens"
    );
    assert!(
        !tables.is_empty(),
        "expected auto-extracted notebook TableSnapshot in picture.screens"
    );

    // 2. Active binding attaches both plot & table to blocks in the 3D scene.
    let active = active_screens(&picture.scene, &picture.screens);
    assert_eq!(
        active.len(),
        picture.screens.len(),
        "every notebook visual must bind onto the 3D scene"
    );

    // 3. Build frame -> renders native table vector/text ops, plot image, and "Add visual" button.
    let frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &picture.screens,
                ..Default::default()
            },
        },
        &measure,
    );

    // "Add visual" button is always discoverable on non-foreign notebooks.
    assert!(frame
        .hits
        .iter()
        .any(|h| h.target == Target::Key(crate::canvas::parts_frame::ActionKey::AddScreen)));
    assert!(frame.ops.iter().any(|op| matches!(
        op,
        DrawOp::Text {
            text,
            what: Thing::KeyWords(crate::canvas::parts_frame::ActionKey::AddScreen),
            ..
        } if text == "Add visual"
    )));

    // Native DataFrame table emits crisp text ("rows x ... cols") and NO DrawOp::Image.
    let table_id = tables[0].id;
    assert!(
        frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Text { text, what, .. }
                if *what == Thing::Screen(table_id) && text.contains("rows x")
        )),
        "expected native DataFrame table dimensions text on 3D card"
    );
    assert!(
        !frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Image { what, .. } if *what == Thing::Screen(table_id)
        )),
        "native table card must not rasterize as DrawOp::Image"
    );

    // Plot emits a DrawOp::Image (when it is the lead card in its stack).
    let plot_id = plots[0].id;
    let plot_selected_frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &picture.screens,
                selected: Some(Target::Screen(plot_id)),
                ..Default::default()
            },
        },
        &measure,
    );
    assert!(plot_selected_frame.ops.iter().any(|op| matches!(
        op,
        DrawOp::Image { what, .. } if *what == Thing::Screen(plot_id)
    )));

    // Expanded candidate picker finds `figures/overview.png` in notebook-ds.
    let cands = screens::candidates(&project_dir, &index);
    assert!(
        cands.iter().any(|p| p.ends_with("figures/overview.png")),
        "expected figures/overview.png in candidates: {cands:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_anchors_visible_across_map_story_walkthrough_and_quiz() {
    use crate::canvas::parts::{
        ChoiceVisual, FocusTarget, QuizChoiceMark, QuizFocus, StoryFocus, TabFocus,
    };
    use crate::canvas::parts_follow::Following;

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let (dir, index, _store, picture) = webapp_fixture("multi-mode", "strips");
    let screens = three_test_screens(&index);
    let first_block = first_block_of(&picture.scene, screens[0].node).unwrap();

    // 1. Story mode (with chapter focus on first_block).
    let story_focus = TabFocus::Story(StoryFocus {
        step: 1,
        blocks: vec![first_block],
        slabs: Vec::new(),
        grounds: vec![first_block.ground],
        bridges: Vec::new(),
        frame_targets: false,
        highlight_all_grounds: false,
    });
    let story_frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &screens,
                tab_focus: Some(&story_focus),
                ..Default::default()
            },
        },
        &measure,
    );
    assert!(
        story_frame
            .hits
            .iter()
            .any(|h| matches!(h.target, Target::Screen(_))),
        "3D visual anchors must remain visible in Story mode"
    );

    // 2. Walkthrough mode (`How it works` / Following).
    let way_idx = picture.first_way().expect("webapp has a request way");
    let way = picture.ways[way_idx].as_ref().expect("way present");
    let walk_frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &screens,
                following: Some(Following {
                    way,
                    stop: 0,
                    since: 5.0,
                    came_from: None,
                }),
                ..Default::default()
            },
        },
        &measure,
    );
    assert!(
        walk_frame
            .hits
            .iter()
            .any(|h| matches!(h.target, Target::Screen(_))),
        "3D visual anchors must remain visible during Walkthroughs"
    );

    // 3. Quiz mode (visuals visible AND zero overlap with A/B/C/D badges).
    let quiz_focus = TabFocus::Quiz(QuizFocus {
        subject: Some(FocusTarget::Block(first_block)),
        choices: vec![
            QuizChoiceMark {
                index: 0,
                letter: 'A',
                target: FocusTarget::Block(first_block),
                visual: ChoiceVisual::Neutral,
            },
            QuizChoiceMark {
                index: 1,
                letter: 'B',
                target: FocusTarget::Ground(0),
                visual: ChoiceVisual::Neutral,
            },
        ],
        answered: false,
    });
    let quiz_frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &screens,
                tab_focus: Some(&quiz_focus),
                ..Default::default()
            },
        },
        &measure,
    );
    let screen_hits: Vec<Bounds<f32>> = quiz_frame
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::Screen(_)))
        .map(|h| h.area)
        .collect();
    assert!(
        !screen_hits.is_empty(),
        "3D visual anchors must remain visible in Quiz mode"
    );
    let badge_boxes: Vec<Bounds<f32>> = quiz_frame
        .ops
        .iter()
        .filter(|op| matches!(op.what(), Thing::QuizBadge(_)))
        .filter_map(|op| op_bounds(op, &measure))
        .collect();
    for s_rect in &screen_hits {
        for b_rect in &badge_boxes {
            assert!(
                !overlaps(s_rect, b_rect, 0.0),
                "3D visual card must never overlap Quiz A/B/C/D badge"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multi_output_stack_and_bidirectional_hover_and_fallback_binding() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let (dir, index, _store, picture) = webapp_fixture("stack-hover", "strips");
    let base = three_test_screens(&index);
    let shared_node = base[0].node;
    let shared_block = first_block_of(&picture.scene, shared_node).unwrap();

    // 1. Three outputs anchored to the exact same block group into one stack.
    let stacked = vec![
        LoadedScreen {
            id: 10,
            kind: ArtifactKind::Plot,
            caption: Some("latency trend".to_string()),
            ..base[0].clone()
        },
        LoadedScreen {
            id: 11,
            kind: ArtifactKind::Table,
            image: None,
            table: Some(TableSnapshot {
                caption: Some("summary stats".to_string()),
                headers: vec!["metric".into(), "p50".into(), "p99".into()],
                rows: vec![
                    vec!["upload".into(), "42.1".into(), "118.4".into()],
                    vec!["scan".into(), "88.0".into(), "210.5".into()],
                ],
                total_rows: 2,
                total_cols: 3,
            }),
            ..base[0].clone()
        },
        LoadedScreen {
            id: 12,
            kind: ArtifactKind::UiScreen,
            ..base[0].clone()
        },
    ];

    let frame = build_screen_frame(&picture, false, &stacked, 30.0, true, &colors, &measure);
    // Only ONE hit target for the stacked block (lead id = 10) with "1 of 3 · chart" badge.
    let screen_hits: Vec<Target> = frame
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::Screen(_)))
        .map(|h| h.target)
        .collect();
    assert_eq!(screen_hits, vec![Target::Screen(10)]);
    assert!(frame.ops.iter().any(|op| matches!(
        op,
        DrawOp::Text { text, what: Thing::Screen(10), .. } if text == "1 of 3 · chart"
    )));

    // Selecting the 2nd stack member switches the lead card to the native table ("2 of 3 · table")
    // AND highlights the connected 3D block with a FocusRing (bidirectional hover/selection).
    let sel_frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &stacked,
                selected: Some(Target::Screen(11)),
                ..Default::default()
            },
        },
        &measure,
    );
    assert!(sel_frame.ops.iter().any(|op| matches!(
        op,
        DrawOp::Text { text, what: Thing::Screen(11), .. } if text == "2 of 3 · table"
    )));
    assert!(sel_frame.ops.iter().any(|op| matches!(
        op,
        DrawOp::Ring {
            what: Thing::FocusRing,
            ..
        }
    )));

    // Hovering the connected 3D block brightens & thickens the visual's leader line.
    let block_hover_frame = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &stacked,
                selected: Some(Target::Block(shared_block)),
                ..Default::default()
            },
        },
        &measure,
    );
    assert!(
        block_hover_frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Line { width, what: Thing::Screen(10), .. } if *width >= 1.95
        )),
        "hovering/selecting connected block must brighten visual leader line"
    );

    // 2. Fallback binding: a visual targeting an unrendered node falls back to its slab's block.
    let slab_ref = und_core::layout_parts::SlabRef {
        ground: shared_block.ground,
        slab: shared_block.slab,
    };
    let fallback_visual = LoadedScreen {
        id: 99,
        node: usize::MAX, // not present directly in scene
        fallback_node: Some(picture.scene.slab(slab_ref).file),
        ..base[0].clone()
    };
    let fallback_list = [fallback_visual];
    let bound = active_screens(&picture.scene, &fallback_list);
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].1.ground, shared_block.ground);
    assert_eq!(bound[0].1.slab, shared_block.slab);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dense_eight_stacks_hierarchy_story_exclusion_and_zero_orbit_teleportation() {
    use crate::anim::button::ItemBeat;
    use crate::canvas::parts::{StoryFocus, TabFocus};
    use crate::canvas::stack::StackCamera;

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let room = (1424.0_f32, 838.0_f32);
    let (dir, index, _store, picture) = webapp_fixture("dense-8-stacks", "strips");

    // Gather 8 distinct blocks across the scene and attach 44 visual outputs
    // across those 8 stacks (mix of charts, native DataFrame tables, and UI screens).
    let mut target_blocks: Vec<(BlockRef, usize, String)> = Vec::new();
    for (g, ground) in picture.scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                if let Some(node) = index.nodes().get(block.node) {
                    target_blocks.push((
                        BlockRef {
                            ground: g,
                            slab: s,
                            block: b,
                        },
                        block.node,
                        node.name.clone(),
                    ));
                }
            }
        }
    }
    assert!(
        target_blocks.len() >= 8,
        "expected at least 8 blocks in webapp fixture, got {}",
        target_blocks.len()
    );
    target_blocks.truncate(8);

    let plot_img = test_screen_image([118, 178, 245]);
    let mut dense_screens: Vec<LoadedScreen> = Vec::new();
    let mut next_id = 1000i64;
    for (stack_i, &(_, node_idx, ref fn_name)) in target_blocks.iter().enumerate() {
        let count = 5 + (stack_i % 3); // 5..7 outputs per stack => 44 total outputs
        for item_i in 0..count {
            let is_table = (stack_i + item_i) % 2 == 1;
            dense_screens.push(LoadedScreen {
                id: next_id,
                node: node_idx,
                fallback_node: Some(node_idx),
                target_id: format!("dense_{stack_i}_{item_i}"),
                file: "analysis.ipynb".to_string(),
                start_line: Some(10),
                end_line: Some(24),
                function_name: fn_name.clone(),
                place: format!("analysis.ipynb#cell-{}", stack_i * 4 + item_i + 1),
                kind: if is_table {
                    ArtifactKind::Table
                } else {
                    ArtifactKind::Plot
                },
                source: Source::NotebookOutput,
                caption: Some(format!("visual stack {stack_i} output {item_i}")),
                cell_ref: Some(format!("cell:{}:0", stack_i * 4 + item_i)),
                label: None,
                out_of_date: false,
                image: (!is_table).then(|| plot_img.clone()),
                table: is_table.then(|| TableSnapshot {
                    caption: Some(format!("table {stack_i}-{item_i}")),
                    headers: vec!["team".into(), "pts".into(), "win_pct".into()],
                    rows: vec![
                        vec!["LAL".into(), "118.2".into(), "0.64".into()],
                        vec!["BOS".into(), "121.4".into(), "0.72".into()],
                    ],
                    total_rows: 30,
                    total_cols: 3,
                }),
            });
            next_id += 1;
        }
    }
    assert!(dense_screens.len() >= 40);

    let inspect_visual_rects = |frame: &crate::canvas::parts_frame::Frame| {
        let mut expanded: Vec<(i64, Bounds<f32>)> = Vec::new();
        let mut pins: Vec<(i64, Bounds<f32>)> = Vec::new();
        for op in &frame.ops {
            if let DrawOp::Rect {
                bounds,
                border: Some(_),
                what: Thing::Screen(id),
                ..
            } = op
            {
                if bounds.size.height >= 50.0 {
                    // Ignore stacked back-card layers by keeping only the
                    // frontmost card per screen id.
                    if let Some(slot) = expanded.iter_mut().find(|(eid, _)| *eid == *id) {
                        slot.1 = *bounds;
                    } else {
                        expanded.push((*id, *bounds));
                    }
                } else if (bounds.size.height - PIN_HEIGHT).abs() < 1.0 {
                    pins.push((*id, *bounds));
                }
            }
        }
        (expanded, pins)
    };

    // 1. Map tab at rest: strictly <= 2 expanded (1 lead card), remaining
    //    stacks render as compact visual pins, zero card/pin/headline overlaps.
    let map_rest = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &dense_screens,
                ..Default::default()
            },
        },
        &measure,
    );
    let (map_expanded, map_pins) = inspect_visual_rects(&map_rest);
    assert_eq!(
        map_expanded.len(),
        1,
        "Map at rest with 8 stacks must expand only 1 lead preview card, got {}",
        map_expanded.len()
    );
    assert!(
        map_pins.len() >= 5,
        "remaining stacks must render as compact 3D visual pins, got {}",
        map_pins.len()
    );
    let headline_boxes: Vec<Bounds<f32>> = map_rest
        .ops
        .iter()
        .filter(|op| matches!(op.what(), Thing::TopLine))
        .filter_map(|op| op_bounds(op, &measure))
        .collect();
    let all_map_rects: Vec<(i64, Bounds<f32>)> = map_expanded
        .iter()
        .chain(map_pins.iter())
        .copied()
        .collect();
    for (i, (id_a, a)) in all_map_rects.iter().enumerate() {
        for (id_b, b) in &all_map_rects[i + 1..] {
            assert!(
                !overlaps(a, b, 0.0),
                "Map visual {id_a} overlaps visual {id_b}: {a:?} vs {b:?}"
            );
        }
        for hb in &headline_boxes {
            assert!(
                !overlaps(a, hb, 0.0),
                "Map visual {id_a} overlaps top-left headline: {a:?} vs {hb:?}"
            );
        }
    }

    // 2. Hovering a compact pin smoothly expands its full preview card
    //    (partial reveal at ItemBeat.lit=0.35 -> full at lit=1.0), while
    //    keeping total expanded cards <= 2.
    let (pin_id, pin_rect) = map_pins[0];
    let pin_center = point(
        pin_rect.origin.x + pin_rect.size.width * 0.5,
        pin_rect.origin.y + pin_rect.size.height * 0.5,
    );
    let mid_items = [(
        Target::Screen(pin_id),
        ItemBeat {
            lit: 0.35,
            sink: 0.0,
            cannot_since: None,
        },
    )];
    let mid_reveal = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: false,
            pointer: Some(pin_center),
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &dense_screens,
                items: &mid_items,
                ..Default::default()
            },
        },
        &measure,
    );
    let full_reveal = build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: Some(pin_center),
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                screens: &dense_screens,
                ..Default::default()
            },
        },
        &measure,
    );
    let (mid_exp, _) = inspect_visual_rects(&mid_reveal);
    let (full_exp, _) = inspect_visual_rects(&full_reveal);
    assert!(mid_exp.len() <= MAX_EXPANDED_CARDS);
    assert!(full_exp.len() <= MAX_EXPANDED_CARDS);
    let mid_rect = mid_exp
        .iter()
        .find(|(id, _)| *id == pin_id)
        .expect("hovered pin must begin expanding at lit=0.35")
        .1;
    let full_rect = full_exp
        .iter()
        .find(|(id, _)| *id == pin_id)
        .expect("hovered pin must fully expand")
        .1;
    assert!(
        mid_rect.size.width < full_rect.size.width - 1.0,
        "mid-reveal width ({}) should scale up smoothly toward full width ({})",
        mid_rect.size.width,
        full_rect.size.width
    );

    // 3. Story tab (`TabFocus::Story`) across rotated orbit angles:
    //    - <= 2 expanded cards
    //    - ZERO overlap with the top-left Story headline zone
    //    - ZERO card-on-card / card-on-pin / pin-on-pin overlap
    //    - ZERO card teleportation (> 60px jump per 5-degree orbit step)
    let story_focus = TabFocus::Story(StoryFocus {
        step: 2,
        blocks: vec![target_blocks[2].0],
        slabs: Vec::new(),
        grounds: vec![target_blocks[2].0.ground],
        bridges: Vec::new(),
        frame_targets: false,
        highlight_all_grounds: false,
    });
    let story_headline_excl = Bounds {
        origin: point(16.0, 12.0),
        size: gpui::size(430.0_f32.min(room.0 * 0.46), 66.0),
    };
    let mut prev_pos: HashMap<i64, Pt> = HashMap::new();
    let mut prev_anchors: Vec<(i64, Pt)> = Vec::new();
    for step in 0..72 {
        let camera = StackCamera {
            turn: FIRST_CAMERA.turn + step as f32 * 5.0,
            ..FIRST_CAMERA
        };
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &dense_screens,
                    tab_focus: Some(&story_focus),
                    orbiting: true,
                    screen_anchors: &prev_anchors,
                    ..Default::default()
                },
            },
            &measure,
        );
        let view = frame.view.expect("Story orbit frame has view");
        let block_hulls: Vec<Vec<Pt>> = picture
            .scene
            .grounds
            .iter()
            .flat_map(|g| g.slabs.iter())
            .flat_map(|s| s.blocks.iter())
            .map(|b| box_outline(&view, &b.area))
            .collect();
        let (expanded, pins) = inspect_visual_rects(&frame);
        assert!(
            expanded.len() <= MAX_EXPANDED_CARDS && !expanded.is_empty(),
            "orbit step {step}: expected 1..=2 expanded cards, got {}",
            expanded.len()
        );
        let all_rects: Vec<(i64, Bounds<f32>)> =
            expanded.iter().chain(pins.iter()).copied().collect();
        for (i, (id_a, a)) in all_rects.iter().enumerate() {
            assert!(
                !overlaps(a, &story_headline_excl, 0.0),
                "orbit step {step}: visual {id_a} overlaps Story headline zone {story_headline_excl:?}: {a:?}"
            );
            for (id_b, b) in &all_rects[i + 1..] {
                assert!(
                    !overlaps(a, b, 0.0),
                    "orbit step {step}: visual {id_a} overlaps visual {id_b}"
                );
            }
        }
        for &(id, rect) in &expanded {
            for hull in &block_hulls {
                assert!(
                    !rect_meets_outline(&rect, hull),
                    "Story orbit step {step}: expanded card {id} overlaps a 3D block hull"
                );
            }
            if let Some(prev) = prev_pos.get(&id) {
                let jump = (rect.origin.x - prev.x).hypot(rect.origin.y - prev.y);
                assert!(
                    jump <= 60.0,
                    "orbit step {step}: expanded card {id} teleported {jump:.1}px (> 60px) from {prev:?} to {:?}",
                    rect.origin
                );
            }
            prev_pos.insert(id, rect.origin);
        }
        prev_anchors = frame.screen_goals;
    }

    // 4. Map tab orbit drag (5-degree steps across 360 degrees):
    //    ZERO teleportation (> 60px), ZERO card-on-3D-block overlaps, and ZERO visual overlaps.
    let mut map_prev_pos: HashMap<i64, Pt> = HashMap::new();
    let mut map_prev_anchors: Vec<(i64, Pt)> = Vec::new();
    for step in 0..72 {
        let camera = StackCamera {
            turn: FIRST_CAMERA.turn + step as f32 * 5.0,
            ..FIRST_CAMERA
        };
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &dense_screens,
                    orbiting: true,
                    screen_anchors: &map_prev_anchors,
                    ..Default::default()
                },
            },
            &measure,
        );
        let view = frame.view.expect("Map orbit frame has view");
        let block_hulls: Vec<Vec<Pt>> = picture
            .scene
            .grounds
            .iter()
            .flat_map(|g| g.slabs.iter())
            .flat_map(|s| s.blocks.iter())
            .map(|b| box_outline(&view, &b.area))
            .collect();
        let (expanded, pins) = inspect_visual_rects(&frame);
        assert!(expanded.len() <= MAX_EXPANDED_CARDS && !expanded.is_empty());
        let all_rects: Vec<(i64, Bounds<f32>)> =
            expanded.iter().chain(pins.iter()).copied().collect();
        for (i, (id_a, a)) in all_rects.iter().enumerate() {
            for (id_b, b) in &all_rects[i + 1..] {
                assert!(
                    !overlaps(a, b, 0.0),
                    "Map orbit step {step}: visual {id_a} overlaps visual {id_b}"
                );
            }
        }
        for &(id, rect) in &expanded {
            for hull in &block_hulls {
                assert!(
                    !rect_meets_outline(&rect, hull),
                    "Map orbit step {step}: expanded card {id} overlaps a 3D block hull"
                );
            }
            if let Some(prev) = map_prev_pos.get(&id) {
                let jump = (rect.origin.x - prev.x).hypot(rect.origin.y - prev.y);
                assert!(
                    jump <= 60.0,
                    "Map orbit step {step}: expanded card {id} teleported {jump:.1}px (> 60px) from {prev:?} to {:?}",
                    rect.origin
                );
            }
            map_prev_pos.insert(id, rect.origin);
        }
        map_prev_anchors = frame.screen_goals;
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stack_metrics_scales_layers_and_padding_consistently() {
    let single = StackMetrics::for_len(1);
    assert_eq!(single.back_layers, 0);
    assert_eq!(single.back_off, 0.0);
    assert_eq!(single.pad_top, 0.0);

    let pair = StackMetrics::for_len(2);
    assert_eq!(pair.back_layers, 1);
    assert_eq!(pair.back_off, 4.0);
    assert_eq!(pair.pad_top, 28.0);

    let many = StackMetrics::for_len(6);
    assert_eq!(many.back_layers, 2);
    assert_eq!(many.back_off, 8.0);
    assert_eq!(many.pad_top, 32.0);
    assert_eq!(many.pad_right, 8.0);
}

#[test]
fn search_local_offsets_finds_closest_clear_spot_and_respects_first_row_stop() {
    let blocked = Bounds {
        origin: point(100.0, 100.0),
        size: gpui::size(40.0, 20.0),
    };
    let found = search_local_offsets(
        (100.0, 100.0),
        (40.0, 20.0),
        (0.0, 400.0),
        (0.0, 400.0),
        &[0.0, -50.0, 50.0],
        &[0.0, -30.0],
        &[],
        true,
        |cand| !overlaps(&cand, &blocked, 0.0),
        |cx, cy| (cx - 100.0).hypot(cy - 100.0),
    )
    .expect("finds clear spot on row 0");
    assert_eq!(found.origin.y, 100.0);
    assert!((found.origin.x - 100.0).abs() == 50.0);
}

#[test]
fn multi_notebook_consolidates_per_file_with_zero_label_overlaps_across_orbit_and_pan() {
    use crate::canvas::parts::{StoryFocus, TabFocus};
    use crate::canvas::stack::StackCamera;

    let dir = std::env::temp_dir().join(format!(
        "und-multi-nb-orbit-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("modules")).unwrap();
    std::fs::write(
        dir.join("README.md"),
        "This is your group repo for your final project for COGS108.\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("modules/superstar_moves.py"),
        "def find_moves():\n    return []\n\ndef compare_moves():\n    return find_moves()\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("modules/eda_plots.py"),
        "def plot_lebron_vs_other_players():\n    return None\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("modules/final_analysis.py"),
        "def lebron_vs_other_superstars():\n    return None\n",
    )
    .unwrap();

    // Create 3 realistic `.ipynb` notebooks each with multiple sections so
    // layout_notebook builds a 2-ground (notebook + code) scene matching real
    // data-science repos.
    let nb_json = |title: &str, call: &str| {
        serde_json::json!({
            "cells": [
                {"cell_type": "markdown", "source": [format!("# {title}\n")]},
                {"cell_type": "code", "source": ["from modules.superstar_moves import compare_moves\ncompare_moves()\n"], "outputs": []},
                {"cell_type": "markdown", "source": ["## Exploratory Data Analysis\n"]},
                {"cell_type": "code", "source": [format!("{call}\n")], "outputs": []},
                {"cell_type": "markdown", "source": ["## Results and Modeling\n"]},
                {"cell_type": "code", "source": ["x = 1 + 1\n"], "outputs": []}
            ],
            "metadata": {},
            "nbformat": 4,
            "nbformat_minor": 5
        })
        .to_string()
    };
    std::fs::write(
        dir.join("01-DataCheckpoint.ipynb"),
        nb_json("Data Cleaning and Wrangling", "from modules.eda_plots import plot_lebron_vs_other_players\nplot_lebron_vs_other_players()"),
    )
    .unwrap();
    std::fs::write(
        dir.join("02-EDACheckpoint.ipynb"),
        nb_json("Exploratory NBA Team Analysis", "from modules.eda_plots import plot_lebron_vs_other_players\nplot_lebron_vs_other_players()"),
    )
    .unwrap();
    std::fs::write(
        dir.join("03-FinalProject.ipynb"),
        nb_json("Lebron impact on team performance and playing style", "from modules.final_analysis import lebron_vs_other_superstars\nlebron_vs_other_superstars()"),
    )
    .unwrap();

    let db = dir.join(".und").join("graph.db");
    und_core::scan(&ScanOptions {
        root: dir.clone(),
        db_path: Some(db.clone()),
        force: true,
    })
    .unwrap();
    let store = Store::open(&db).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let picture = PartsPicture::from_store(&index, &store, "sample-notebooks", &dir)
        .expect("notebook project produces a 3D PartsPicture");

    // Attach 36 mixed charts & tables spread across ALL notebook section blocks
    // (3 notebooks x 3 sections x 4 outputs each = 36 outputs across 9 blocks).
    let plot_img = test_screen_image([118, 178, 245]);
    let mut screens: Vec<LoadedScreen> = Vec::new();
    let mut next_id = 1i64;
    for ground in &picture.scene.grounds {
        if ground.kind != und_core::parts::PartKind::Notebook {
            continue;
        }
        for slab in &ground.slabs {
            for block in &slab.blocks {
                let node = &index.nodes()[block.node];
                for k in 0..4 {
                    let is_table = k % 2 == 0;
                    screens.push(LoadedScreen {
                        id: next_id,
                        node: block.node,
                        fallback_node: Some(slab.file),
                        target_id: node.id.clone(),
                        file: index.nodes()[slab.file].id.clone(),
                        start_line: node.start_line,
                        end_line: node.end_line,
                        function_name: node.name.clone(),
                        place: format!("{}#cell-{}", index.nodes()[slab.file].id, k + 1),
                        kind: if is_table {
                            ArtifactKind::Table
                        } else {
                            ArtifactKind::Plot
                        },
                        source: Source::NotebookOutput,
                        caption: Some(format!("output {k}")),
                        cell_ref: Some(format!("cell:{k}:0")),
                        label: None,
                        out_of_date: false,
                        image: (!is_table).then(|| plot_img.clone()),
                        table: is_table.then(|| TableSnapshot {
                            caption: None,
                            headers: vec!["team".into(), "win_pct".into()],
                            rows: vec![vec!["LAL".into(), "0.64".into()]],
                            total_rows: 10,
                            total_cols: 2,
                        }),
                    });
                    next_id += 1;
                }
            }
        }
    }
    assert!(
        screens.len() >= 24,
        "expected dense multi-section outputs, got {}",
        screens.len()
    );

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    // Realistic Story canvas room above the bottom floating Story bar on a laptop window.
    let story_room = (1280.0_f32, 520.0_f32);
    let story_focus = TabFocus::Story(StoryFocus {
        step: 0,
        ..StoryFocus::default()
    });
    let story_headline = Bounds {
        origin: point(16.0, 12.0),
        size: gpui::size(430.0, 66.0),
    };

    for step in 0..36 {
        let camera = StackCamera {
            turn: FIRST_CAMERA.turn + step as f32 * 10.0,
            ..FIRST_CAMERA
        };
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera,
                colors: &colors,
                size: story_room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &screens,
                    tab_focus: Some(&story_focus),
                    orbiting: step > 0,
                    ..Default::default()
                },
            },
            &measure,
        );

        let mut expanded_ids: Vec<i64> = Vec::new();
        let mut pin_rects: Vec<(i64, Bounds<f32>)> = Vec::new();
        let mut label_rects: Vec<(String, Bounds<f32>)> = Vec::new();
        for op in &frame.ops {
            match op {
                DrawOp::Rect {
                    bounds,
                    border: Some(_),
                    what: Thing::Screen(id),
                    ..
                } => {
                    if bounds.size.height >= 50.0 {
                        if !expanded_ids.contains(id) {
                            expanded_ids.push(*id);
                        }
                    } else if (bounds.size.height - PIN_HEIGHT).abs() < 1.0 {
                        pin_rects.push((*id, *bounds));
                    }
                }
                DrawOp::Text {
                    text,
                    what: Thing::GroundName(_) | Thing::FileName(_),
                    ..
                } => {
                    if let Some(b) = op_bounds(op, &measure) {
                        label_rects.push((text.clone(), b));
                    }
                }
                _ => {}
            }
        }
        assert_eq!(
            expanded_ids.len(),
            1,
            "step {step}: expected 1 expanded lead chart card, got {}",
            expanded_ids.len()
        );
        assert!(
            pin_rects.len() <= 2,
            "step {step}: 3 notebooks must consolidate into <= 2 compact pins (not 8-pill spaghetti), got {}",
            pin_rects.len()
        );
        for (pid, pr) in &pin_rects {
            assert!(
                !overlaps(pr, &story_headline, 0.0),
                "step {step}: pin {pid} overlapped Story headline"
            );
            for (lbl, lr) in &label_rects {
                assert!(
                    !overlaps(pr, lr, 0.0),
                    "step {step}: pin {pid} ({pr:?}) overlapped label `{lbl}` ({lr:?})"
                );
            }
        }
    }

    // Story Beat 1 on generic course template README uses the real notebook topic + lead notebook file.
    let overview = index.overview();
    let story = crate::canvas::overview::StoryState::from_project_with_story(
        "sample-notebooks",
        &index,
        &overview,
        None,
        None,
        &[],
        12,
    );
    let stop1 = &story.stops[0];
    assert!(
        stop1.explanation.to_lowercase().contains("lebron"),
        "expected Story beat 1 to surface lead notebook topic instead of course template README, got: {}",
        stop1.explanation
    );
    assert!(
        stop1
            .key_files
            .iter()
            .any(|f| f.file_name.ends_with(".ipynb")),
        "expected Story beat 1 key files to include lead notebook, got: {:?}",
        stop1.key_files
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn orbit_zoom_and_callout_stay_clear_of_blocks_bridges_and_labels() {
    use crate::canvas::parts::{StoryFocus, TabFocus};
    use crate::canvas::stack::StackCamera;

    let dir = std::env::temp_dir().join(format!(
        "und-screens-orbit-zoom-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("modules")).unwrap();
    std::fs::write(
        dir.join("modules/superstar_moves.py"),
        "def find_moves():\n    return []\n\ndef compare_moves():\n    return find_moves()\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("modules/eda_plots.py"),
        "def plot_lebron_vs_other_players():\n    return None\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("modules/final_analysis.py"),
        "def lebron_vs_other_superstars():\n    return None\n",
    )
    .unwrap();

    let nb_json = |title: &str, call: &str| {
        serde_json::json!({
            "cells": [
                {"cell_type": "markdown", "source": [format!("# {title}\n")]},
                {"cell_type": "code", "source": ["from modules.superstar_moves import compare_moves\ncompare_moves()\n"], "outputs": []},
                {"cell_type": "markdown", "source": ["## Exploratory Data Analysis\n"]},
                {"cell_type": "code", "source": [format!("{call}\n")], "outputs": []},
                {"cell_type": "markdown", "source": ["## Results and Modeling\n"]},
                {"cell_type": "code", "source": ["x = 1 + 1\n"], "outputs": []}
            ],
            "metadata": {},
            "nbformat": 4,
            "nbformat_minor": 5
        })
        .to_string()
    };
    std::fs::write(
        dir.join("01-DataCheckpoint.ipynb"),
        nb_json(
            "Data Cleaning",
            "from modules.eda_plots import plot_lebron_vs_other_players\nplot_lebron_vs_other_players()",
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("02-EDACheckpoint.ipynb"),
        nb_json(
            "Exploratory Analysis",
            "from modules.eda_plots import plot_lebron_vs_other_players\nplot_lebron_vs_other_players()",
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("03-FinalProject.ipynb"),
        nb_json(
            "Final Modeling",
            "from modules.final_analysis import lebron_vs_other_superstars\nlebron_vs_other_superstars()",
        ),
    )
    .unwrap();

    let db = dir.join(".und").join("graph.db");
    und_core::scan(&ScanOptions {
        root: dir.clone(),
        db_path: Some(db.clone()),
        force: true,
    })
    .unwrap();
    let store = Store::open(&db).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let picture = PartsPicture::from_store(&index, &store, "sample-notebooks", &dir)
        .expect("notebook project produces a 3D PartsPicture");

    let plot_img = test_screen_image([118, 178, 245]);
    let mut screens: Vec<LoadedScreen> = Vec::new();
    let mut next_id = 1i64;
    for ground in &picture.scene.grounds {
        if ground.kind != und_core::parts::PartKind::Notebook {
            continue;
        }
        for slab in &ground.slabs {
            for block in &slab.blocks {
                let node = &index.nodes()[block.node];
                for k in 0..4 {
                    let is_table = k % 2 == 0;
                    screens.push(LoadedScreen {
                        id: next_id,
                        node: block.node,
                        fallback_node: Some(slab.file),
                        target_id: node.id.clone(),
                        file: index.nodes()[slab.file].id.clone(),
                        start_line: node.start_line,
                        end_line: node.end_line,
                        function_name: node.name.clone(),
                        place: format!("{}#cell-{}", index.nodes()[slab.file].id, k + 1),
                        kind: if is_table {
                            ArtifactKind::Table
                        } else {
                            ArtifactKind::Plot
                        },
                        source: Source::NotebookOutput,
                        caption: Some(
                            "fitted line: expected change in win% = 0.193 + (-0.386) x last season's win%"
                                .to_string(),
                        ),
                        cell_ref: Some(format!("cell:{k}:0")),
                        label: None,
                        out_of_date: false,
                        image: (!is_table).then(|| plot_img.clone()),
                        table: is_table.then(|| TableSnapshot {
                            caption: None,
                            headers: vec!["team".into(), "win_pct".into()],
                            rows: vec![vec!["LAL".into(), "0.64".into()]],
                            total_rows: 10,
                            total_cols: 2,
                        }),
                    });
                    next_id += 1;
                }
            }
        }
    }

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let story_focus = TabFocus::Story(StoryFocus {
        step: 0,
        ..StoryFocus::default()
    });

    let audit_frame = |label: &str,
                       room: (f32, f32),
                       camera: StackCamera,
                       orbiting: bool,
                       is_story: bool,
                       prev_anchors: &[(i64, Pt)]| {
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &screens,
                    general: picture.general,
                    tab_focus: is_story.then_some(&story_focus),
                    orbiting,
                    screen_anchors: prev_anchors,
                    ..Default::default()
                },
            },
            &measure,
        );
        let view = frame.view.expect("frame has view");
        let block_hulls: Vec<Vec<Pt>> = picture
            .scene
            .grounds
            .iter()
            .flat_map(|g| g.slabs.iter())
            .flat_map(|s| s.blocks.iter())
            .map(|b| box_outline(&view, &b.area))
            .collect();
        let bridge_hulls: Vec<Vec<Pt>> = picture
            .scene
            .bridges
            .iter()
            .map(|b| box_outline(&view, &b.area))
            .collect();

        let mut expanded: HashMap<i64, Bounds<f32>> = HashMap::new();
        let mut pins: Vec<(i64, Bounds<f32>)> = Vec::new();
        let mut callout_texts: Vec<(i64, Bounds<f32>)> = Vec::new();
        let mut labels: Vec<(String, Bounds<f32>)> = Vec::new();

        for op in &frame.ops {
            match op {
                DrawOp::Rect {
                    bounds,
                    border: Some(_),
                    what: Thing::Screen(id),
                    ..
                } => {
                    if bounds.size.height >= 50.0 {
                        expanded.insert(*id, *bounds);
                    } else if (bounds.size.height - PIN_HEIGHT).abs() < 1.0 {
                        pins.push((*id, *bounds));
                    }
                }
                DrawOp::Text {
                    size,
                    what: Thing::Screen(id),
                    ..
                } if *size >= 14.0 => {
                    if let Some(b) = op_bounds(op, &measure) {
                        callout_texts.push((*id, b));
                    }
                }
                DrawOp::Text {
                    text,
                    what:
                        Thing::GroundName(_) | Thing::FileName(_) | Thing::BlockName(_) | Thing::Tag(_),
                    ..
                } => {
                    if let Some(b) = op_bounds(op, &measure) {
                        labels.push((text.clone(), b));
                    }
                }
                DrawOp::Rect {
                    bounds,
                    what: Thing::Tag(_),
                    ..
                } => {
                    labels.push(("tag-pill".to_string(), *bounds));
                }
                _ => {}
            }
        }

        // Expanded cards must NEVER overlap any 3D block, bridge, label, or pin.
        for (&id, rect) in &expanded {
            for hull in &block_hulls {
                assert!(
                    !rect_meets_outline(rect, hull),
                    "{label}: expanded card {id} ({rect:?}) overlaps a 3D block hull"
                );
            }
            for hull in &bridge_hulls {
                assert!(
                    !rect_meets_outline(rect, hull),
                    "{label}: expanded card {id} ({rect:?}) overlaps a 3D bridge hull"
                );
            }
            for (lbl, lr) in &labels {
                assert!(
                    !overlaps(rect, lr, 0.0),
                    "{label}: expanded card {id} ({rect:?}) overlaps label `{lbl}` ({lr:?})"
                );
            }
            for &(pid, pr) in &pins {
                assert!(
                    !overlaps(rect, &pr, 0.0),
                    "{label}: expanded card {id} overlaps compact pin {pid}"
                );
            }
        }

        // Compact pins must NEVER overlap any 3D block, bridge, label, or other pin.
        for (i, &(pid, pr)) in pins.iter().enumerate() {
            for hull in &block_hulls {
                assert!(
                    !rect_meets_outline(&pr, hull),
                    "{label}: compact pin {pid} ({pr:?}) overlaps a 3D block hull"
                );
            }
            for hull in &bridge_hulls {
                assert!(
                    !rect_meets_outline(&pr, hull),
                    "{label}: compact pin {pid} ({pr:?}) overlaps a 3D bridge hull"
                );
            }
            for (lbl, lr) in &labels {
                assert!(
                    !overlaps(&pr, lr, 0.0),
                    "{label}: compact pin {pid} ({pr:?}) overlaps label `{lbl}` ({lr:?})"
                );
            }
            for &(other_id, other_rect) in &pins[i + 1..] {
                assert!(
                    !overlaps(&pr, &other_rect, 0.0),
                    "{label}: compact pin {pid} overlaps compact pin {other_id}"
                );
            }
        }

        // Screen callout text must NEVER appear during orbit, NEVER be orphaned
        // without its expanded card, NEVER detach > 160px from its card, and
        // NEVER overlap blocks, labels, cards, or pins.
        if orbiting {
            assert!(
                callout_texts.is_empty(),
                "{label}: screen callout must stay hidden while orbiting"
            );
        }
        let mut callout_union: HashMap<i64, Bounds<f32>> = HashMap::new();
        for &(cid, tb) in &callout_texts {
            let card = expanded.get(&cid).unwrap_or_else(|| {
                panic!("{label}: orphaned screen callout for hidden card {cid}")
            });
            for hull in &block_hulls {
                assert!(
                    !rect_meets_outline(&tb, hull),
                    "{label}: callout for card {cid} overlaps a 3D block hull"
                );
            }
            for (lbl, lr) in &labels {
                assert!(
                    !overlaps(&tb, lr, 0.0),
                    "{label}: callout for card {cid} overlaps label `{lbl}`"
                );
            }
            for &(pid, pr) in &pins {
                assert!(
                    !overlaps(&tb, &pr, 0.0),
                    "{label}: callout for card {cid} overlaps compact pin {pid}"
                );
            }
            assert!(
                !overlaps(&tb, card, 0.0),
                "{label}: callout for card {cid} overlaps its own card"
            );
            callout_union
                .entry(cid)
                .and_modify(|u| {
                    let x0 = u.origin.x.min(tb.origin.x);
                    let y0 = u.origin.y.min(tb.origin.y);
                    let x1 = (u.origin.x + u.size.width).max(tb.origin.x + tb.size.width);
                    let y1 = (u.origin.y + u.size.height).max(tb.origin.y + tb.size.height);
                    *u = Bounds {
                        origin: point(x0, y0),
                        size: gpui::size(x1 - x0, y1 - y0),
                    };
                })
                .or_insert(tb);
        }
        for (cid, cb) in &callout_union {
            let card = expanded[cid];
            let dx = if cb.origin.x > card.origin.x + card.size.width {
                cb.origin.x - (card.origin.x + card.size.width)
            } else if card.origin.x > cb.origin.x + cb.size.width {
                card.origin.x - (cb.origin.x + cb.size.width)
            } else {
                0.0
            };
            let dy = if cb.origin.y > card.origin.y + card.size.height {
                cb.origin.y - (card.origin.y + card.size.height)
            } else if card.origin.y > cb.origin.y + cb.size.height {
                card.origin.y - (cb.origin.y + cb.size.height)
            } else {
                0.0
            };
            let gap = dx.hypot(dy);
            assert!(
                gap <= 160.0,
                "{label}: callout for card {cid} detached {gap:.1}px (> 160px) from card {card:?} -> {cb:?}"
            );
        }

        frame.screen_goals
    };

    // Full 360-degree Map orbit (dragging + settled), Story orbit, deep zoom, and pan.
    let mut prev_map_anchors: Vec<(i64, Pt)> = Vec::new();
    for deg in (0..360).step_by(15) {
        let cam = StackCamera {
            turn: FIRST_CAMERA.turn + deg as f32,
            ..FIRST_CAMERA
        };
        prev_map_anchors = audit_frame(
            &format!("map-orbit-{deg}"),
            (1280.0, 740.0),
            cam,
            true,
            false,
            &prev_map_anchors,
        );
        if deg % 45 == 0 {
            audit_frame(
                &format!("map-settled-{deg}"),
                (1280.0, 740.0),
                cam,
                false,
                false,
                &[],
            );
        }
        audit_frame(
            &format!("story-orbit-{deg}"),
            (1280.0, 520.0),
            cam,
            true,
            true,
            &[],
        );
    }

    // Deep zoom (2.0x and 2.4x) and off-screen pan must stay 100% overlap-free
    // and cleanly omit cards/callouts when blocks fill the viewport or anchor leaves.
    for &(z, turn, pan_x, pan_y) in &[
        (2.0_f32, 45.0_f32, 0.0_f32, 0.0_f32),
        (2.4, 45.0, 0.0, 0.0),
        (2.4, 90.0, 0.0, 0.0),
        (2.4, 135.0, -140.0, 80.0),
        (1.0, 45.0, -450.0, 0.0),
        (1.0, 45.0, 450.0, 0.0),
    ] {
        let cam = StackCamera {
            turn,
            zoom: z,
            pan_x,
            pan_y,
            ..FIRST_CAMERA
        };
        audit_frame(
            &format!("map-zoom-{z}-t{turn}-pan{pan_x}"),
            (1280.0, 740.0),
            cam,
            false,
            false,
            &[],
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "writes SVG+PNG frames for a real project when UND_VERIFY_PROJECT and UND_QA_OUT are set"]
fn verify_real_project_frames_svg_and_png() {
    use crate::canvas::parts::{StoryFocus, TabFocus};
    use crate::canvas::parts_frame::{RunRow, RunTarget};
    use crate::canvas::parts_svg::{to_svg, write_svg_and_png};
    use crate::canvas::stack::StackCamera;

    let Some(project_dir) = std::env::var_os("UND_VERIFY_PROJECT").map(std::path::PathBuf::from)
    else {
        return;
    };
    let Some(out_dir) = std::env::var_os("UND_QA_OUT").map(std::path::PathBuf::from) else {
        return;
    };
    let _ = std::fs::create_dir_all(&out_dir);

    let db = out_dir.join("graph.db");
    let _ = std::fs::remove_file(&db);
    let shelf = und_core::screens::Shelf::at(&out_dir.join("shelf"));
    let report = und_core::scan::scan_with_shelf(
        &ScanOptions {
            root: project_dir.clone(),
            db_path: Some(db),
            force: true,
        },
        &shelf,
    )
    .expect("scan project with shelf");
    let store = Store::open(&report.db_path).expect("open project graph.db");
    let index = GraphIndex::new(store.load_graph().expect("load graph"));
    let project_name = project_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project");
    let picture = PartsPicture::from_store_with_shelf(
        &index,
        &store,
        project_name,
        &project_dir,
        Some(&shelf),
    )
    .expect("build PartsPicture");
    println!(
        "loaded {} screens (general={}, grounds={})",
        picture.screens.len(),
        picture.general,
        picture.scene.grounds.len()
    );

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let story_focus = TabFocus::Story(StoryFocus {
        step: 0,
        ..StoryFocus::default()
    });

    struct VerifyCase {
        name: &'static str,
        room: (f32, f32),
        camera: StackCamera,
        is_story: bool,
        with_offer: bool,
        orbiting: bool,
    }
    let cases = [
        VerifyCase {
            name: "01-map-offer",
            room: (1280.0, 740.0),
            camera: FIRST_CAMERA,
            is_story: false,
            with_offer: true,
            orbiting: false,
        },
        VerifyCase {
            name: "02-story-rest",
            room: (1280.0, 520.0),
            camera: FIRST_CAMERA,
            is_story: true,
            with_offer: false,
            orbiting: false,
        },
        VerifyCase {
            name: "03-story-orbit-105",
            room: (1280.0, 520.0),
            camera: StackCamera {
                turn: 105.0,
                ..FIRST_CAMERA
            },
            is_story: true,
            with_offer: false,
            orbiting: true,
        },
        VerifyCase {
            name: "04-story-orbit-195",
            room: (1280.0, 520.0),
            camera: StackCamera {
                turn: 195.0,
                ..FIRST_CAMERA
            },
            is_story: true,
            with_offer: false,
            orbiting: true,
        },
        VerifyCase {
            name: "05-story-orbit-285",
            room: (1280.0, 520.0),
            camera: StackCamera {
                turn: 285.0,
                ..FIRST_CAMERA
            },
            is_story: true,
            with_offer: false,
            orbiting: true,
        },
        VerifyCase {
            name: "06-story-panned-down",
            room: (1280.0, 520.0),
            camera: StackCamera {
                pan_y: 185.0,
                ..FIRST_CAMERA
            },
            is_story: true,
            with_offer: false,
            orbiting: false,
        },
    ];

    let offer = RunRow::Offer {
        agent: "Claude Code",
        estimate: 39_900,
        target: RunTarget::Project,
    };
    for case in cases {
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: case.camera,
                colors: &colors,
                size: case.room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &picture.screens,
                    general: picture.general,
                    tab_focus: case.is_story.then_some(&story_focus),
                    run: case.with_offer.then_some(offer),
                    orbiting: case.orbiting,
                    ..Default::default()
                },
            },
            &measure,
        );
        let svg = to_svg(&frame.ops, case.room.0, case.room.1, colors.canvas, &fonts);
        let (svg_path, png_path) = write_svg_and_png(&out_dir, case.name, &svg);
        println!("wrote {} (png: {:?})", svg_path.display(), png_path);
    }
}
