//! 4-Shelf Territory Map canvas with micro-dot drafting background, peeking
//! neighbor districts, zero-crossing parallel orthogonal fibers (`BusRoute`),
//! pan/zoom camera, and clean Quiz mode hooks for Sub-Issue 5 reuse.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    bounds, canvas, div, fill, hsla, point, px, rgb, rgba, size, svg, AnyElement, Bounds,
    BoxShadow, ClickEvent, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Point,
    ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, Window,
};
use und_core::layout_territory::{
    build_territory, build_territory_for_quiz, BusKind, BusRoute, TerritoryCard, TerritoryScene,
};
use und_core::overview::{Overview, OverviewPart};
use und_core::plain::plain_role_for_file;
use und_core::view::GraphIndex;

use crate::assets::{
    icon_path_for_file, FONT_MONO_FAMILY, FONT_UI_FAMILY, ICON_CSS, ICON_GNUBASH, ICON_GO,
    ICON_HTML5, ICON_JAVASCRIPT, ICON_PYTHON, ICON_REACT, ICON_RUST, ICON_TYPESCRIPT, ICON_VITE,
};
use crate::state::{CameraState, LabelMode};
use crate::theme::{ThemeMode, ThemeTokens};

/// Responsive breakpoint below which the Territory Map switches to a calm
/// vertically stacked shelf layout so cards never clip horizontally.
pub const RESPONSIVE_STACK_WIDTH: f32 = 1200.0;

/// Optional Quiz-mode visual overlay so Sub-Issue 5 can embed the exact same
/// interactive `TerritoryCanvas` with custom click callbacks.
#[derive(Debug, Clone, Default)]
pub struct QuizCanvasOverlay {
    pub subject_id: Option<String>,
    pub choice_ids: Vec<String>,
    pub correct_id: Option<String>,
    pub wrong_id: Option<String>,
}

pub type CanvasUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type CardClickAction = Rc<dyn Fn(TerritoryCard, &mut Window, &mut gpui::App)>;
pub type CardHoverAction = Rc<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;
pub type PartSelectAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type LabelModeAction = Rc<dyn Fn(LabelMode, &mut Window, &mut gpui::App)>;
pub type PanDeltaAction = Rc<dyn Fn(f32, f32, &mut Window, &mut gpui::App)>;
pub type WheelZoomAction = Rc<dyn Fn(f32, &mut Window, &mut gpui::App)>;
pub type DragPointAction = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by `TerritoryCanvas` back to its host view (`Map` or `Quiz`).
pub struct TerritoryCallbacks {
    pub on_click_card: CardClickAction,
    pub on_hover_card: CardHoverAction,
    pub on_clear_selection: CanvasUnitAction,
    pub on_select_neighbor_part: PartSelectAction,
    pub on_toggle_label_mode: LabelModeAction,
    pub on_zoom_in: CanvasUnitAction,
    pub on_zoom_out: CanvasUnitAction,
    pub on_fit_camera: CanvasUnitAction,
    pub on_pan_delta: PanDeltaAction,
    pub on_wheel_zoom: WheelZoomAction,
    pub on_drag_start: DragPointAction,
    pub on_drag_move: DragPointAction,
    pub on_drag_end: CanvasUnitAction,
}

/// All inputs required to render one frame of `TerritoryCanvas`.
pub struct TerritoryCanvasProps<'a> {
    pub index: &'a GraphIndex,
    pub overview: &'a Overview,
    pub active_view_id: &'a str,
    pub selected_file_id: Option<&'a str>,
    pub hovered_card_id: Option<&'a str>,
    pub hovered_target_id: Option<&'a str>,
    pub label_mode: LabelMode,
    pub camera: CameraState,
    pub theme: &'a ThemeTokens,
    pub window_width: f32,
    pub quiz_overlay: Option<&'a QuizCanvasOverlay>,
}

/// Maps `TerritoryCard::icon_kind` or file path to a bundled icon.
pub fn icon_for_card(icon_kind: &str, file_label: &str) -> Option<&'static str> {
    if let Some(by_file) = icon_path_for_file(file_label) {
        return Some(by_file);
    }
    match icon_kind.to_ascii_lowercase().as_str() {
        "react" | "tsx" | "jsx" => Some(ICON_REACT),
        "typescript" | "ts" => Some(ICON_TYPESCRIPT),
        "javascript" | "js" => Some(ICON_JAVASCRIPT),
        "go" => Some(ICON_GO),
        "html" | "html5" => Some(ICON_HTML5),
        "css" | "scss" => Some(ICON_CSS),
        "rust" | "rs" => Some(ICON_RUST),
        "python" | "py" => Some(ICON_PYTHON),
        "shell" | "bash" | "sh" => Some(ICON_GNUBASH),
        "vite" => Some(ICON_VITE),
        _ => None,
    }
}

/// Resolves a harmonious `ThemeTokens` color for a bundled icon path.
pub fn icon_tint(icon_path: &str, theme: &ThemeTokens) -> u32 {
    match icon_path {
        ICON_REACT | ICON_TYPESCRIPT => theme.accent_outgoing,
        ICON_RUST | ICON_HTML5 | ICON_JAVASCRIPT => theme.accent_incoming,
        ICON_CSS | ICON_VITE => theme.syntax_keyword,
        ICON_PYTHON | ICON_GO => theme.syntax_type,
        ICON_GNUBASH => theme.accent_success,
        _ => theme.text_secondary,
    }
}

/// Renders the full interactive 4-Shelf Territory Map workspace.
pub fn render_territory_canvas(
    props: TerritoryCanvasProps<'_>,
    callbacks: TerritoryCallbacks,
) -> AnyElement {
    let theme = props.theme;
    let is_quiz_mode = props.quiz_overlay.is_some();
    let scene = if let Some(q) = props.quiz_overlay {
        build_territory_for_quiz(
            props.index,
            props.active_view_id,
            q.subject_id.as_deref(),
            &q.choice_ids,
        )
    } else {
        // When no card is clicked yet, hovering any card previews its live fibers.
        let focus_id = props.selected_file_id.or(props.hovered_card_id);
        build_territory(props.index, props.active_view_id, focus_id)
    };
    let is_compact = props.window_width < RESPONSIVE_STACK_WIDTH;

    let Some(scene) = scene else {
        return div()
            .flex_1()
            .size_full()
            .bg(rgb(theme.canvas_bg))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(14.0))
                    .text_color(rgb(theme.text_secondary))
                    .child("This folder has no mapped files yet."),
            )
            .into_any_element();
    };

    let active_part = find_active_part(props.overview, props.active_view_id);
    let district_icon = district_icon_for_scene(props.index, active_part, &scene);
    let file_count = active_part
        .map(|p| p.files)
        .unwrap_or_else(|| scene.shelves.iter().map(|s| s.cards.len()).sum());
    let folder_subtitle = active_part
        .map(|p| p.folder.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());

    let neighbor_rail =
        (!is_compact && !is_quiz_mode && props.overview.parts.len() > 1).then(|| {
            render_neighbor_districts(
                props.index,
                props.overview,
                props.active_view_id,
                theme,
                Rc::clone(&callbacks.on_select_neighbor_part),
            )
        });

    let parent_view = props.active_view_id.split_once('|').map(|(head, _)| {
        let parent_name = active_part
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "all files".to_string());
        (head.to_string(), parent_name)
    });

    let active_district_body = if is_compact {
        render_stacked_territory(
            &scene,
            district_icon,
            folder_subtitle.as_deref(),
            file_count,
            parent_view
                .as_ref()
                .map(|(id, name)| (id.as_str(), name.as_str())),
            props.label_mode,
            props.quiz_overlay,
            theme,
            &callbacks,
        )
    } else {
        render_spatial_territory(
            &scene,
            district_icon,
            folder_subtitle.as_deref(),
            file_count,
            parent_view
                .as_ref()
                .map(|(id, name)| (id.as_str(), name.as_str())),
            props.label_mode,
            props.hovered_target_id,
            props.camera,
            props.quiz_overlay,
            theme,
            &callbacks,
        )
    };

    let bottom_legend = if is_quiz_mode {
        render_quiz_legend(theme)
    } else {
        render_fiber_legend(theme)
    };
    let bottom_zoom = (!is_compact).then(|| {
        render_zoom_capsule(
            props.camera,
            theme,
            Rc::clone(&callbacks.on_zoom_out),
            Rc::clone(&callbacks.on_zoom_in),
            Rc::clone(&callbacks.on_fit_camera),
        )
    });

    let on_clear = Rc::clone(&callbacks.on_clear_selection);
    let on_drag_start = Rc::clone(&callbacks.on_drag_start);
    let on_drag_move = Rc::clone(&callbacks.on_drag_move);
    let on_drag_end = Rc::clone(&callbacks.on_drag_end);
    let on_pan_delta = Rc::clone(&callbacks.on_pan_delta);
    let on_wheel_zoom = Rc::clone(&callbacks.on_wheel_zoom);

    let dot_color = theme.canvas_dot;
    let cam_pan_x = props.camera.pan_x;
    let cam_pan_y = props.camera.pan_y;
    let cam_zoom = props.camera.zoom;

    div()
        .id("territory-canvas-viewport")
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .bg(rgb(theme.canvas_bg))
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                on_drag_start(event.position, window, cx);
            },
        )
        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
            if event.pressed_button == Some(MouseButton::Left) {
                on_drag_move(event.position, window, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, window, cx| {
            on_drag_end(window, cx);
        })
        .on_click(move |_: &ClickEvent, window, cx| {
            on_clear(window, cx);
        })
        .on_scroll_wheel(move |event: &ScrollWheelEvent, window, cx| {
            let delta = event.delta.pixel_delta(px(24.0));
            if event.modifiers.platform || event.modifiers.control {
                let dy = f32::from(delta.y);
                if dy.abs() > 0.01 {
                    let step = (dy * 0.0035).clamp(-0.18, 0.18);
                    on_wheel_zoom(step, window, cx);
                }
            } else {
                on_pan_delta(f32::from(delta.x), f32::from(delta.y), window, cx);
            }
        })
        // Micro-dot architectural drafting board grid.
        .child(
            canvas(
                |_, _, _| (),
                move |vp_bounds, _, window, _| {
                    paint_dot_grid(vp_bounds, dot_color, cam_pan_x, cam_pan_y, cam_zoom, window);
                },
            )
            .absolute()
            .inset_0(),
        )
        // Main content layer: peeking neighbor districts + sculpted active district.
        .child(
            div()
                .relative()
                .size_full()
                .flex()
                .items_start()
                .children(neighbor_rail)
                .child(active_district_body),
        )
        // Bottom-left fiber legend capsule.
        .child(
            div()
                .absolute()
                .left(px(20.0))
                .bottom(px(16.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(bottom_legend),
        )
        // Bottom-right zoom and Fit controls capsule.
        .children(bottom_zoom.map(|capsule| {
            div()
                .absolute()
                .right(px(20.0))
                .bottom(px(16.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(capsule)
        }))
        .into_any_element()
}

/// Paints the subtle micro-dot drafting grid smoothly synchronized with pan/zoom.
fn paint_dot_grid(
    vp_bounds: Bounds<Pixels>,
    dot_color: u32,
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    window: &mut Window,
) {
    let step = (20.0 * zoom).clamp(12.0, 36.0);
    let width = f32::from(vp_bounds.size.width);
    let height = f32::from(vp_bounds.size.height);
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    let ox = pan_x.rem_euclid(step);
    let oy = pan_y.rem_euclid(step);
    let dot_size = px(1.5);
    let color = rgba(dot_color);

    let mut y = oy;
    while y < height {
        let mut x = ox;
        while x < width {
            window.paint_quad(fill(
                bounds(
                    point(vp_bounds.origin.x + px(x), vp_bounds.origin.y + px(y)),
                    size(dot_size, dot_size),
                ),
                color,
            ));
            x += step;
        }
        y += step;
    }
}

/// About how many letters of a title fit on a neighbor card.
const NEIGHBOR_TITLE_CHARS: usize = 17;

/// The titles of the neighbor cards, each at most `most` letters. A title
/// that is too long is cut at its end, unless another title starts the
/// same way: then they would all look alike ("Web app (package…"), so
/// the middle is cut instead and the end, where they differ, stays:
/// "Web app…ages/web)" beside "Web app…es/admin)".
fn neighbor_titles(names: &[&str], most: usize) -> Vec<String> {
    let most = most.max(5);
    let cut_end = |name: &str| -> String {
        let letters: Vec<char> = name.chars().collect();
        if letters.len() <= most {
            return name.to_string();
        }
        letters[..most - 1]
            .iter()
            .chain(['\u{2026}'].iter())
            .collect()
    };
    let shared_start = |a: &str, b: &str| -> usize {
        a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
    };
    names
        .iter()
        .enumerate()
        .map(|(number, &name)| {
            let letters: Vec<char> = name.chars().collect();
            if letters.len() <= most {
                return name.to_string();
            }
            let alike = names
                .iter()
                .enumerate()
                .any(|(other, &them)| other != number && shared_start(name, them) >= most - 1);
            if !alike {
                return cut_end(name);
            }
            // The first word or words (the name before its folder in
            // brackets), at most half of the room, then the end.
            let base = name
                .find(" (")
                .map_or(letters.len(), |at| name[..at].chars().count());
            let head = base.min((most - 1) / 2);
            let tail = most - 1 - head;
            letters[..head]
                .iter()
                .chain(['\u{2026}'].iter())
                .chain(letters[letters.len() - tail..].iter())
                .collect()
        })
        .collect()
}

/// Renders peeking neighbor districts along the left edge so spatial context is never lost.
fn render_neighbor_districts(
    index: &GraphIndex,
    overview: &Overview,
    active_view_id: &str,
    theme: &ThemeTokens,
    on_select: PartSelectAction,
) -> AnyElement {
    let active_base = active_view_id
        .split_once('|')
        .map(|(head, _)| head)
        .unwrap_or(active_view_id);

    let neighbors: Vec<&OverviewPart> = overview
        .parts
        .iter()
        .filter(|part| part.id != active_base && part.files > 0)
        .take(3)
        .collect();
    let names: Vec<&str> = neighbors.iter().map(|part| part.name.as_str()).collect();
    let titles = neighbor_titles(&names, NEIGHBOR_TITLE_CHARS);

    let cards = neighbors
        .into_iter()
        .zip(titles)
        .enumerate()
        .map(|(idx, (part, title))| {
            let view_id = part.id.clone();
            let cb = Rc::clone(&on_select);
            let icon = sample_icon_for_part(index, part);
            let preview_files = preview_roles_for_part(index, part, 4);
            let folder_display = if part.folder.is_empty() {
                "project root".to_string()
            } else {
                part.folder.trim_end_matches('/').to_string()
            };

            div()
                .id(SharedString::from(format!("neighbor-district-{idx}")))
                .w(px(148.0))
                .rounded(px(14.0))
                .bg(rgb(theme.surface_sheet))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .px(px(13.0))
                .py(px(12.0))
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgb(theme.surface_primary))
                        .border_color(rgba(theme.border_strong))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    cb(view_id.clone(), window, cx);
                })
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(icon.map(|path| {
                            svg()
                                .path(path)
                                .w(px(13.0))
                                .h(px(13.0))
                                .mb(px(3.0))
                                .text_color(rgb(icon_tint(path, theme)))
                        }))
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_secondary))
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(10.5))
                                .text_color(rgb(theme.text_muted))
                                .child(folder_display),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .child(format_file_count(part.files)),
                        ),
                )
                .child(div().flex().flex_col().gap(px(6.0)).pt(px(4.0)).children(
                    preview_files.into_iter().map(|label| {
                        div()
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_muted))
                            .child(label)
                    }),
                ))
        })
        .collect::<Vec<_>>();

    div()
        .flex_shrink_0()
        .h_full()
        .pl(px(14.0))
        .pt(px(32.0))
        .pb(px(64.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .children(cards)
        .into_any_element()
}

/// Renders the full desktop 2-column x 2-row spatial Territory district with
/// pan/zoom transform and zero-crossing parallel orthogonal bus fibers.
#[allow(clippy::too_many_arguments)]
fn render_spatial_territory(
    scene: &TerritoryScene,
    district_icon: Option<&'static str>,
    folder_subtitle: Option<&str>,
    file_count: usize,
    parent_view: Option<(&str, &str)>,
    label_mode: LabelMode,
    hovered_target_id: Option<&str>,
    camera: CameraState,
    quiz_overlay: Option<&QuizCanvasOverlay>,
    theme: &ThemeTokens,
    callbacks: &TerritoryCallbacks,
) -> AnyElement {
    let base_zoom = if quiz_overlay.is_some() && scene.height > 620.0 {
        (620.0 / scene.height).clamp(0.68, 1.0)
    } else {
        1.0
    };
    let zoom = (camera.zoom * base_zoom).clamp(CameraState::MIN_ZOOM, CameraState::MAX_ZOOM);
    let scene_w = scene.width * zoom;
    let scene_h = scene.height * zoom;
    let has_selection = scene
        .shelves
        .iter()
        .any(|s| s.cards.iter().any(|c| c.selected));

    let shadow_color = match theme.mode {
        ThemeMode::Light => hsla(0.6, 0.12, 0.08, 0.08),
        ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.36),
    };

    // Clone routes for the GPUI vector canvas layer.
    let routes_for_paint: Vec<BusRoute> = scene.routes.clone();
    let incoming_color = theme.accent_incoming;
    let outgoing_color = theme.accent_outgoing;
    let success_color = theme.accent_success;
    let hovered_owned = hovered_target_id.map(ToOwned::to_owned);
    let quiz_proof_pts: Option<Vec<(f32, f32)>> = quiz_overlay.and_then(|q| {
        let subject = q.subject_id.as_deref()?;
        let answer = q.correct_id.as_deref()?;
        build_quiz_proof_route(scene, subject, answer)
    });

    let mut positioned_elements: Vec<AnyElement> = Vec::new();

    for shelf in &scene.shelves {
        // Shelf heading placed right above its cards.
        positioned_elements.push(
            div()
                .absolute()
                .left(px((shelf.x + 14.0) * zoom))
                .top(px((shelf.y + 6.0) * zoom))
                .font_family(FONT_UI_FAMILY)
                .text_size(px((12.0 * zoom).clamp(10.5, 16.0)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_muted))
                .child(shelf.title)
                .into_any_element(),
        );

        for card in &shelf.cards {
            positioned_elements.push(render_spatial_card(
                card,
                has_selection,
                label_mode,
                zoom,
                quiz_overlay,
                theme,
                Rc::clone(&callbacks.on_click_card),
                Rc::clone(&callbacks.on_hover_card),
            ));
        }
    }

    let header = render_district_header(
        &scene.title,
        district_icon,
        folder_subtitle,
        file_count,
        parent_view,
        label_mode,
        quiz_overlay.is_some(),
        theme,
        Rc::clone(&callbacks.on_toggle_label_mode),
        Rc::clone(&callbacks.on_select_neighbor_part),
    );

    let inner_w = scene_w.max(640.0);
    let sheet_w = inner_w + 36.0;

    let district_sheet = div()
        .id("territory-district-sheet")
        .w(px(sheet_w))
        .rounded(px(18.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .shadow(vec![BoxShadow {
            color: shadow_color,
            offset: point(px(0.0), px(10.0)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
        }])
        .p(px(18.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(
            div()
                .relative()
                .w(px(inner_w))
                .h(px(scene_h.max(360.0)))
                // Zero-crossing orthogonal parallel bus fibers painted underneath cards.
                .child(
                    canvas(
                        |_, _, _| (),
                        move |canvas_bounds, _, window, _| {
                            if let Some(ref proof_pts) = quiz_proof_pts {
                                paint_quiz_proof_wire(
                                    canvas_bounds,
                                    proof_pts,
                                    zoom,
                                    success_color,
                                    window,
                                );
                            } else {
                                paint_bus_routes(
                                    canvas_bounds,
                                    &routes_for_paint,
                                    zoom,
                                    incoming_color,
                                    outgoing_color,
                                    hovered_owned.as_deref(),
                                    window,
                                );
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .children(positioned_elements),
        );

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(24.0))
        .px(px(20.0))
        .pb(px(64.0))
        .child(
            div()
                .relative()
                .left(px(camera.pan_x))
                .top(px(camera.pan_y))
                .child(district_sheet),
        )
        .into_any_element()
}

/// Renders one card at its exact `TerritoryCard` world coordinates.
#[allow(clippy::too_many_arguments)]
fn render_spatial_card(
    card: &TerritoryCard,
    has_selection: bool,
    label_mode: LabelMode,
    zoom: f32,
    quiz_overlay: Option<&QuizCanvasOverlay>,
    theme: &ThemeTokens,
    on_click: CardClickAction,
    on_hover: CardHoverAction,
) -> AnyElement {
    let icon_path = icon_for_card(&card.icon_kind, &card.file_label);
    let primary_text = match label_mode {
        LabelMode::PlainEnglish => card.plain_label.clone(),
        LabelMode::FileNames => card.file_label.clone(),
    };
    let secondary_text = match label_mode {
        LabelMode::PlainEnglish if card.file_label != card.plain_label => {
            Some(card.file_label.clone())
        }
        LabelMode::FileNames if card.plain_label != card.file_label => {
            Some(card.plain_label.clone())
        }
        _ => None,
    };

    // Determine card visual elevation (calm bare row at rest, sculpted card when selected/connected).
    let quiz_state = quiz_overlay.map(|q| {
        if q.correct_id.as_deref() == Some(card.id.as_str()) {
            QuizVisual::Correct
        } else if q.wrong_id.as_deref() == Some(card.id.as_str()) {
            QuizVisual::Wrong
        } else if q.subject_id.as_deref() == Some(card.id.as_str()) {
            QuizVisual::Subject
        } else if q.choice_ids.iter().any(|id| id == &card.id) {
            QuizVisual::Choice
        } else {
            QuizVisual::Background
        }
    });

    let elevated = card.selected
        || card.connected.is_some()
        || matches!(
            quiz_state,
            Some(
                QuizVisual::Subject | QuizVisual::Choice | QuizVisual::Correct | QuizVisual::Wrong
            )
        );
    let dimmed = (has_selection && !card.selected && card.connected.is_none())
        || matches!(quiz_state, Some(QuizVisual::Background));

    let border_col = match quiz_state {
        Some(QuizVisual::Subject) => rgb(theme.accent_outgoing),
        Some(QuizVisual::Correct) => rgb(theme.accent_success),
        Some(QuizVisual::Wrong) => rgb(theme.accent_danger),
        Some(QuizVisual::Choice) => rgba(theme.border_strong),
        _ => {
            if card.selected {
                rgba(theme.border_strong)
            } else if card.connected.is_some() {
                rgba(theme.border_subtle)
            } else {
                rgba(0x0000_0000)
            }
        }
    };

    let bg_col = match quiz_state {
        Some(QuizVisual::Correct) => match theme.mode {
            ThemeMode::Light => rgba((theme.accent_success << 8) | 0x14),
            ThemeMode::Dark => rgba((theme.accent_success << 8) | 0x20),
        },
        Some(QuizVisual::Wrong) => match theme.mode {
            ThemeMode::Light => rgba((theme.accent_danger << 8) | 0x14),
            ThemeMode::Dark => rgba((theme.accent_danger << 8) | 0x22),
        },
        Some(QuizVisual::Subject) => rgb(theme.surface_elevated),
        Some(QuizVisual::Choice) => rgb(theme.surface_sheet),
        Some(QuizVisual::Background) => rgba(0x0000_0000),
        None => {
            if card.selected {
                rgb(theme.surface_elevated)
            } else if elevated {
                rgb(theme.surface_sheet)
            } else {
                rgba(0x0000_0000)
            }
        }
    };

    let show_sub_label = card.selected
        || matches!(
            quiz_state,
            Some(QuizVisual::Subject | QuizVisual::Correct | QuizVisual::Wrong)
        );
    let bold_label = card.selected
        || card.connected.is_some()
        || matches!(
            quiz_state,
            Some(
                QuizVisual::Subject | QuizVisual::Choice | QuizVisual::Correct | QuizVisual::Wrong
            )
        );

    let text_col = if bold_label {
        rgb(theme.text_primary)
    } else if dimmed {
        rgb(theme.text_muted)
    } else {
        rgb(theme.text_secondary)
    };

    let right_meta = if quiz_state.is_some() {
        None
    } else if card.opens.is_some() {
        Some(format_file_count(card.weight))
    } else if card.selected || card.connected.is_some() {
        card.loc.map(format_line_count)
    } else {
        None
    };

    let quiz_mark = match quiz_state {
        Some(QuizVisual::Correct) => Some(render_quiz_mark(true, theme.accent_success)),
        Some(QuizVisual::Wrong) => Some(render_quiz_mark(false, theme.accent_danger)),
        _ => None,
    };

    let card_clone = card.clone();
    let card_id = SharedString::from(format!("territory-card-{}", card.id));
    let font_size = (13.0 * zoom).clamp(11.5, 16.0);
    let sub_font_size = (11.0 * zoom).clamp(10.0, 13.5);
    let icon_sz = (15.0 * zoom).clamp(12.0, 20.0);

    let is_clickable = !matches!(
        quiz_state,
        Some(QuizVisual::Background | QuizVisual::Subject)
    );

    let mut container = div()
        .id(card_id)
        .absolute()
        .left(px(card.x * zoom))
        .top(px(card.y * zoom))
        .w(px(card.width * zoom))
        .h(px(card.height * zoom))
        .rounded(px(10.0 * zoom))
        .px(px(11.0 * zoom))
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0 * zoom))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        });

    if is_clickable {
        let hover_id = card.id.clone();
        let allow_hover_preview = quiz_overlay.is_none();
        container = container
            .cursor_pointer()
            .hover(|s| {
                s.bg(rgb(theme.surface_elevated))
                    .border_color(rgba(theme.border_strong))
            })
            .active(|s| s.opacity(0.82))
            .when(allow_hover_preview, |el| {
                el.on_hover(move |hovered, window, cx| {
                    if *hovered {
                        on_hover(Some(hover_id.clone()), window, cx);
                    } else {
                        on_hover(None, window, cx);
                    }
                })
            })
            .on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                on_click(card_clone.clone(), window, cx);
            });
    }

    // Left rail accent for Quiz subject / answer focus.
    if matches!(
        quiz_state,
        Some(QuizVisual::Subject | QuizVisual::Correct | QuizVisual::Wrong)
    ) {
        let rail = match quiz_state {
            Some(QuizVisual::Correct) => rgb(theme.accent_success),
            Some(QuizVisual::Wrong) => rgb(theme.accent_danger),
            _ => rgb(theme.accent_outgoing),
        };
        container = container.border_l_2().border_color(rail);
    }

    container
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(9.0 * zoom))
                .children(icon_path.map(|path| {
                    svg()
                        .path(path)
                        .w(px(icon_sz))
                        .h(px(icon_sz))
                        .flex_shrink_0()
                        .text_color(if dimmed {
                            rgb(theme.text_muted)
                        } else {
                            rgb(icon_tint(path, theme))
                        })
                }))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(font_size))
                                .font_weight(if bold_label {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(text_col)
                                .child(primary_text),
                        )
                        .when(show_sub_label, |col| {
                            col.children(secondary_text.map(|sub| {
                                div()
                                    .truncate()
                                    .font_family(FONT_MONO_FAMILY)
                                    .text_size(px(sub_font_size))
                                    .text_color(rgb(theme.text_muted))
                                    .child(sub)
                            }))
                        }),
                ),
        )
        .children(quiz_mark)
        .children(right_meta.map(|meta| {
            div()
                .flex_shrink_0()
                .font_family(FONT_UI_FAMILY)
                .text_size(px((11.5 * zoom).clamp(10.0, 14.0)))
                .text_color(rgb(theme.text_muted))
                .child(meta)
        }))
        .into_any_element()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuizVisual {
    Subject,
    Choice,
    Correct,
    Wrong,
    Background,
}

/// Responsive `< 1200px` stacked shelf fallback so narrow windows stay crisp and scrollable.
#[allow(clippy::too_many_arguments)]
fn render_stacked_territory(
    scene: &TerritoryScene,
    district_icon: Option<&'static str>,
    folder_subtitle: Option<&str>,
    file_count: usize,
    parent_view: Option<(&str, &str)>,
    label_mode: LabelMode,
    quiz_overlay: Option<&QuizCanvasOverlay>,
    theme: &ThemeTokens,
    callbacks: &TerritoryCallbacks,
) -> AnyElement {
    let has_selection = scene
        .shelves
        .iter()
        .any(|s| s.cards.iter().any(|c| c.selected));

    let header = render_district_header(
        &scene.title,
        district_icon,
        folder_subtitle,
        file_count,
        parent_view,
        label_mode,
        quiz_overlay.is_some(),
        theme,
        Rc::clone(&callbacks.on_toggle_label_mode),
        Rc::clone(&callbacks.on_select_neighbor_part),
    );

    let shelf_blocks = scene
        .shelves
        .iter()
        .map(|shelf| {
            let rows =
                shelf
                    .cards
                    .iter()
                    .map(|card| {
                        let icon_path = icon_for_card(&card.icon_kind, &card.file_label);
                        let primary = match label_mode {
                            LabelMode::PlainEnglish => card.plain_label.clone(),
                            LabelMode::FileNames => card.file_label.clone(),
                        };
                        let card_clone = card.clone();
                        let cb = Rc::clone(&callbacks.on_click_card);
                        let quiz_state = quiz_overlay.map(|q| {
                            if q.subject_id.as_deref() == Some(card.id.as_str()) {
                                QuizVisual::Subject
                            } else if q.correct_id.as_deref() == Some(card.id.as_str()) {
                                QuizVisual::Correct
                            } else if q.wrong_id.as_deref() == Some(card.id.as_str()) {
                                QuizVisual::Wrong
                            } else if q.choice_ids.iter().any(|id| id == &card.id) {
                                QuizVisual::Choice
                            } else {
                                QuizVisual::Background
                            }
                        });
                        let elevated = card.selected
                            || card.connected.is_some()
                            || matches!(
                                quiz_state,
                                Some(
                                    QuizVisual::Subject
                                        | QuizVisual::Choice
                                        | QuizVisual::Correct
                                        | QuizVisual::Wrong
                                )
                            );
                        let dimmed = (has_selection && !elevated)
                            || matches!(quiz_state, Some(QuizVisual::Background));
                        let row_bg = match quiz_state {
                            Some(QuizVisual::Correct) => rgba((theme.accent_success << 8) | 0x18),
                            Some(QuizVisual::Wrong) => rgba((theme.accent_danger << 8) | 0x18),
                            Some(QuizVisual::Subject) => rgb(theme.surface_elevated),
                            Some(QuizVisual::Choice) => rgb(theme.surface_sheet),
                            Some(QuizVisual::Background) => rgba(0x0000_0000),
                            None if card.selected => rgb(theme.surface_elevated),
                            None if card.connected.is_some() => rgb(theme.surface_sheet),
                            None => rgba(0x0000_0000),
                        };
                        let row_border = match quiz_state {
                            Some(QuizVisual::Subject) => rgb(theme.accent_outgoing),
                            Some(QuizVisual::Correct) => rgb(theme.accent_success),
                            Some(QuizVisual::Wrong) => rgb(theme.accent_danger),
                            Some(QuizVisual::Choice) => rgba(theme.border_strong),
                            Some(QuizVisual::Background) => rgba(0x0000_0000),
                            None if card.selected => rgba(theme.border_strong),
                            None if card.connected.is_some() => rgba(theme.border_subtle),
                            None => rgba(0x0000_0000),
                        };
                        let quiz_mark = match quiz_state {
                            Some(QuizVisual::Correct) => {
                                Some(render_quiz_mark(true, theme.accent_success))
                            }
                            Some(QuizVisual::Wrong) => {
                                Some(render_quiz_mark(false, theme.accent_danger))
                            }
                            _ => None,
                        };

                        div()
                            .id(SharedString::from(format!("stack-card-{}", card.id)))
                            .w_full()
                            .rounded(px(10.0))
                            .px(px(12.0))
                            .py(px(9.0))
                            .bg(row_bg)
                            .border_1()
                            .border_color(row_border)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme.surface_elevated)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                cb(card_clone.clone(), window, cx);
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap(px(9.0))
                                    .children(icon_path.map(|path| {
                                        svg()
                                            .path(path)
                                            .w(px(15.0))
                                            .h(px(15.0))
                                            .flex_shrink_0()
                                            .text_color(if dimmed {
                                                rgb(theme.text_muted)
                                            } else {
                                                rgb(icon_tint(path, theme))
                                            })
                                    }))
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(13.0))
                                            .font_weight(if elevated {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if dimmed {
                                                rgb(theme.text_muted)
                                            } else {
                                                rgb(theme.text_primary)
                                            })
                                            .child(primary),
                                    ),
                            )
                            .children(quiz_mark)
                            .children(quiz_overlay.is_none().then_some(card.loc).flatten().map(
                                |loc| {
                                    div()
                                        .flex_shrink_0()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(11.5))
                                        .text_color(rgb(theme.text_muted))
                                        .child(format_line_count(loc))
                                },
                            ))
                    })
                    .collect::<Vec<_>>();

            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .px(px(6.0))
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text_muted))
                        .child(shelf.title),
                )
                .children(rows)
        })
        .collect::<Vec<_>>();

    div()
        .id("territory-stacked-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .p(px(18.0))
        .pb(px(68.0))
        .child(
            div()
                .w_full()
                .rounded(px(16.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(header)
                .children(shelf_blocks),
        )
        .into_any_element()
}

/// Renders the district header bar: icon, title, folder path, file count, and
/// the `Plain English | File names` segmented toggle.
#[allow(clippy::too_many_arguments)]
fn render_district_header(
    title: &str,
    district_icon: Option<&'static str>,
    folder_subtitle: Option<&str>,
    file_count: usize,
    parent_view: Option<(&str, &str)>,
    label_mode: LabelMode,
    is_quiz_mode: bool,
    theme: &ThemeTokens,
    on_toggle_mode: LabelModeAction,
    on_select_parent: PartSelectAction,
) -> AnyElement {
    let cb_plain = Rc::clone(&on_toggle_mode);
    let cb_files = on_toggle_mode;
    let back_to_parent =
        (!is_quiz_mode)
            .then_some(parent_view)
            .flatten()
            .map(|(parent_id, parent_name)| {
                let pid = parent_id.to_string();
                let cb = Rc::clone(&on_select_parent);
                div()
                    .id("territory-back-parent-btn")
                    .flex_shrink_0()
                    .h(px(28.0))
                    .px(px(11.0))
                    .rounded_full()
                    .bg(rgba(theme.control_bg))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text_secondary))
                    .hover(|s| {
                        s.bg(rgba(theme.control_hover_bg))
                            .text_color(rgb(theme.text_primary))
                    })
                    .active(|s| s.opacity(0.78))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        cb(pid.clone(), window, cx);
                    })
                    .child(format!("All of {parent_name}"))
            });

    let toggle = div()
        .flex_shrink_0()
        .h(px(32.0))
        .px(px(3.0))
        .rounded_full()
        .bg(rgba(theme.control_bg))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .items_center()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(render_mode_pill(
            "label-mode-plain",
            "Plain English",
            label_mode == LabelMode::PlainEnglish,
            theme,
            move |w, cx| cb_plain(LabelMode::PlainEnglish, w, cx),
        ))
        .child(render_mode_pill(
            "label-mode-files",
            "File names",
            label_mode == LabelMode::FileNames,
            theme,
            move |w, cx| cb_files(LabelMode::FileNames, w, cx),
        ));

    let subtitle_children: Vec<AnyElement> = if is_quiz_mode {
        vec![div()
            .truncate()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.text_muted))
            .child("Click one of the 4 highlighted files to answer")
            .into_any_element()]
    } else {
        let mut items = Vec::new();
        if let Some(folder) = folder_subtitle {
            items.push(
                div()
                    .truncate()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_muted))
                    .child(folder.to_string())
                    .into_any_element(),
            );
        }
        items.push(
            div()
                .flex_shrink_0()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(rgb(theme.text_muted))
                .child(format_file_count(file_count))
                .into_any_element(),
        );
        items
    };

    div()
        .w_full()
        .px(px(6.0))
        .pb(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(10.0))
                .children(back_to_parent)
                .children(district_icon.map(|path| {
                    svg()
                        .path(path)
                        .w(px(16.0))
                        .h(px(16.0))
                        .flex_shrink_0()
                        .text_color(rgb(icon_tint(path, theme)))
                }))
                .child(
                    div()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(15.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(title.to_string()),
                )
                .children(subtitle_children),
        )
        .child(toggle)
        .into_any_element()
}

fn render_mode_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    theme: &ThemeTokens,
    on_click: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let mut btn = div()
        .id(id)
        .h(px(26.0))
        .px(px(11.0))
        .rounded_full()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            rgb(theme.text_primary)
        } else {
            rgb(theme.text_secondary)
        })
        .on_click(move |_: &ClickEvent, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(label);
    if active {
        btn = btn
            .bg(rgba(theme.control_active_bg))
            .border_1()
            .border_color(rgba(theme.border_strong));
    }
    btn.into_any_element()
}

/// Paints rounded zero-crossing orthogonal parallel fibers via GPUI `PathBuilder`.
fn paint_bus_routes(
    canvas_bounds: Bounds<Pixels>,
    routes: &[BusRoute],
    zoom: f32,
    incoming_color: u32,
    outgoing_color: u32,
    hovered_target_id: Option<&str>,
    window: &mut Window,
) {
    let ox = f32::from(canvas_bounds.origin.x);
    let oy = f32::from(canvas_bounds.origin.y);

    for route in routes {
        if route.points.len() < 2 {
            continue;
        }
        let color_hex = match route.kind {
            BusKind::UsedBy => incoming_color,
            BusKind::Uses => outgoing_color,
        };
        let is_pulsed =
            hovered_target_id.is_some_and(|target| route.from == target || route.to == target);

        let pts: Vec<(f32, f32)> = route
            .points
            .iter()
            .map(|&(x, y)| (ox + x * zoom, oy + y * zoom))
            .collect();

        if is_pulsed {
            if let Some(glow) = build_rounded_polyline(&pts, (8.0 * zoom).clamp(4.0, 12.0), 6.0) {
                let glow_rgba = (color_hex << 8) | 0x44;
                window.paint_path(glow, rgba(glow_rgba));
            }
        }

        let stroke_w = if is_pulsed {
            (2.8 * zoom).clamp(2.2, 4.0)
        } else {
            (1.8 * zoom).clamp(1.3, 2.8)
        };
        if let Some(path) = build_rounded_polyline(&pts, (8.0 * zoom).clamp(4.0, 12.0), stroke_w) {
            window.paint_path(path, rgb(color_hex));
        }
    }
}

/// Computes a clean zero-crossing orthogonal route connecting the Quiz subject
/// card and the proven answer card through the outer or center gutter.
fn build_quiz_proof_route(
    scene: &TerritoryScene,
    subject_id: &str,
    answer_id: &str,
) -> Option<Vec<(f32, f32)>> {
    if subject_id == answer_id {
        return None;
    }
    let find_card = |id: &str| {
        scene
            .shelves
            .iter()
            .flat_map(|s| s.cards.iter())
            .find(|c| c.id == id)
    };
    let a = find_card(subject_id)?;
    let b = find_card(answer_id)?;

    let ay = a.y + a.height * 0.5;
    let by = b.y + b.height * 0.5;
    let same_col = (a.x - b.x).abs() < 40.0;

    if same_col {
        let on_right_col = a.x > scene.width * 0.4;
        if on_right_col {
            let right_edge = (a.x + a.width).max(b.x + b.width);
            let lane_x = (right_edge + 24.0).min(scene.width - 10.0);
            Some(vec![
                (a.x + a.width, ay),
                (lane_x, ay),
                (lane_x, by),
                (b.x + b.width, by),
            ])
        } else {
            let left_edge = a.x.min(b.x);
            let lane_x = (left_edge - 24.0).max(10.0);
            Some(vec![(a.x, ay), (lane_x, ay), (lane_x, by), (b.x, by)])
        }
    } else {
        let (left_card, right_card) = if a.x < b.x { (a, b) } else { (b, a) };
        let ly = left_card.y + left_card.height * 0.5;
        let ry = right_card.y + right_card.height * 0.5;
        let mid_x = (left_card.x + left_card.width + right_card.x) * 0.5;
        Some(vec![
            (left_card.x + left_card.width, ly),
            (mid_x, ly),
            (mid_x, ry),
            (right_card.x, ry),
        ])
    }
}

/// Paints the emerald proof wire connecting the Quiz subject and right answer.
fn paint_quiz_proof_wire(
    canvas_bounds: Bounds<Pixels>,
    pts: &[(f32, f32)],
    zoom: f32,
    color_hex: u32,
    window: &mut Window,
) {
    if pts.len() < 2 {
        return;
    }
    let ox = f32::from(canvas_bounds.origin.x);
    let oy = f32::from(canvas_bounds.origin.y);
    let scaled: Vec<(f32, f32)> = pts
        .iter()
        .map(|&(x, y)| (ox + x * zoom, oy + y * zoom))
        .collect();
    let radius = (10.0 * zoom).clamp(5.0, 14.0);
    if let Some(glow) = build_rounded_polyline(&scaled, radius, (5.5 * zoom).clamp(3.5, 7.0)) {
        window.paint_path(glow, rgba((color_hex << 8) | 0x2E));
    }
    if let Some(path) = build_rounded_polyline(&scaled, radius, (2.2 * zoom).clamp(1.6, 3.2)) {
        window.paint_path(path, rgb(color_hex));
    }
}

/// Paints a crisp vector checkmark (correct) or cross (wrong) on a Quiz card.
fn render_quiz_mark(is_correct: bool, color: u32) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let x = b.origin.x;
            let y = b.origin.y;
            let w = b.size.width;
            let h = b.size.height;
            if is_correct {
                let mut builder = PathBuilder::stroke(px(1.8));
                builder.move_to(point(x + w * 0.18, y + h * 0.54));
                builder.line_to(point(x + w * 0.42, y + h * 0.78));
                builder.line_to(point(x + w * 0.84, y + h * 0.24));
                if let Ok(path) = builder.build() {
                    window.paint_path(path, rgb(color));
                }
            } else {
                let mut b1 = PathBuilder::stroke(px(1.8));
                b1.move_to(point(x + w * 0.24, y + h * 0.24));
                b1.line_to(point(x + w * 0.76, y + h * 0.76));
                if let Ok(path) = b1.build() {
                    window.paint_path(path, rgb(color));
                }
                let mut b2 = PathBuilder::stroke(px(1.8));
                b2.move_to(point(x + w * 0.76, y + h * 0.24));
                b2.line_to(point(x + w * 0.24, y + h * 0.76));
                if let Ok(path) = b2.build() {
                    window.paint_path(path, rgb(color));
                }
            }
        },
    )
    .w(px(14.0))
    .h(px(14.0))
    .flex_shrink_0()
    .into_any_element()
}

/// The frame of a legend: a pill with a thin border. The legend of the
/// Flat map and the legend of the Stack share it, so that they look alike.
pub(crate) fn legend_capsule(theme: &ThemeTokens) -> gpui::Div {
    div()
        .h(px(34.0))
        .px(px(14.0))
        .rounded_full()
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .items_center()
        .gap(px(16.0))
}

/// The short bar that stands for a line on the map, in the line's color.
pub(crate) fn legend_bar(color: u32) -> gpui::Div {
    div().w(px(14.0)).h(px(2.5)).rounded_full().bg(rgb(color))
}

/// One entry of a legend: a small sample of the mark, then its name.
pub(crate) fn legend_entry(
    theme: &ThemeTokens,
    sample: impl IntoElement,
    label: &'static str,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(sample)
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_secondary))
                .child(label),
        )
}

/// Bottom-left Quiz legend capsule matching `M89pYu.png` (horizontal wire bars, zero status dots).
fn render_quiz_legend(theme: &ThemeTokens) -> AnyElement {
    legend_capsule(theme)
        .child(legend_entry(
            theme,
            legend_bar(theme.accent_outgoing),
            "Question focus",
        ))
        .child(legend_entry(
            theme,
            legend_bar(theme.accent_success),
            "Proven answer link",
        ))
        .into_any_element()
}

/// Builds a GPUI stroke path along an orthogonal polyline with smooth rounded corners.
fn build_rounded_polyline(
    pts: &[(f32, f32)],
    corner_radius: f32,
    stroke_width: f32,
) -> Option<gpui::Path<Pixels>> {
    if pts.len() < 2 {
        return None;
    }
    let mut builder = PathBuilder::stroke(px(stroke_width));
    builder.move_to(point(px(pts[0].0), px(pts[0].1)));

    for i in 1..pts.len() - 1 {
        let prev = pts[i - 1];
        let curr = pts[i];
        let next = pts[i + 1];

        let dx1 = curr.0 - prev.0;
        let dy1 = curr.1 - prev.1;
        let len1 = (dx1 * dx1 + dy1 * dy1).sqrt();

        let dx2 = next.0 - curr.0;
        let dy2 = next.1 - curr.1;
        let len2 = (dx2 * dx2 + dy2 * dy2).sqrt();

        if len1 < 0.5 || len2 < 0.5 {
            builder.line_to(point(px(curr.0), px(curr.1)));
            continue;
        }

        let r = corner_radius.min(len1 * 0.45).min(len2 * 0.45);
        let p_in = (curr.0 - (dx1 / len1) * r, curr.1 - (dy1 / len1) * r);
        let p_out = (curr.0 + (dx2 / len2) * r, curr.1 + (dy2 / len2) * r);

        builder.line_to(point(px(p_in.0), px(p_in.1)));
        builder.curve_to(
            point(px(p_out.0), px(p_out.1)),
            point(px(curr.0), px(curr.1)),
        );
    }

    let last = pts[pts.len() - 1];
    builder.line_to(point(px(last.0), px(last.1)));
    builder.build().ok()
}

/// Bottom-left fiber legend capsule (uses horizontal wire bars, zero status dots).
fn render_fiber_legend(theme: &ThemeTokens) -> AnyElement {
    legend_capsule(theme)
        .child(legend_entry(
            theme,
            legend_bar(theme.accent_incoming),
            USED_BY_WORDS,
        ))
        .child(legend_entry(
            theme,
            legend_bar(theme.accent_outgoing),
            USES_WORDS,
        ))
        .into_any_element()
}

/// The names of the two kinds of lines, in the legend of the Flat map
/// and in the legend of the Stack.
pub(crate) const USED_BY_WORDS: &str = "Used by";
pub(crate) const USES_WORDS: &str = "Uses";

/// Bottom-right zoom and Fit control capsule (`- 100% + Fit`).
fn render_zoom_capsule(
    camera: CameraState,
    theme: &ThemeTokens,
    on_zoom_out: CanvasUnitAction,
    on_zoom_in: CanvasUnitAction,
    on_fit: CanvasUnitAction,
) -> AnyElement {
    div()
        .h(px(34.0))
        .px(px(6.0))
        .rounded_full()
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(
            div()
                .id("map-zoom-out-btn")
                .w(px(26.0))
                .h(px(26.0))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text_secondary))
                .hover(|s| {
                    s.bg(rgba(theme.control_hover_bg))
                        .text_color(rgb(theme.text_primary))
                })
                .active(|s| s.opacity(0.78))
                .on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    on_zoom_out(window, cx);
                })
                .child("-"),
        )
        .child(
            div()
                .w(px(46.0))
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_MONO_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_primary))
                .child(format!("{}%", camera.zoom_percent())),
        )
        .child(
            div()
                .id("map-zoom-in-btn")
                .w(px(26.0))
                .h(px(26.0))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text_secondary))
                .hover(|s| {
                    s.bg(rgba(theme.control_hover_bg))
                        .text_color(rgb(theme.text_primary))
                })
                .active(|s| s.opacity(0.78))
                .on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    on_zoom_in(window, cx);
                })
                .child("+"),
        )
        .child(
            div()
                .id("map-zoom-fit-btn")
                .h(px(26.0))
                .px(px(10.0))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_secondary))
                .hover(|s| {
                    s.bg(rgba(theme.control_hover_bg))
                        .text_color(rgb(theme.text_primary))
                })
                .active(|s| s.opacity(0.78))
                .on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    on_fit(window, cx);
                })
                .child("Fit"),
        )
        .into_any_element()
}

fn find_active_part<'a>(overview: &'a Overview, active_view_id: &str) -> Option<&'a OverviewPart> {
    let base = active_view_id
        .split_once('|')
        .map(|(head, _)| head)
        .unwrap_or(active_view_id);
    overview.parts.iter().find(|p| p.id == base)
}

fn district_icon_for_scene(
    index: &GraphIndex,
    active_part: Option<&OverviewPart>,
    scene: &TerritoryScene,
) -> Option<&'static str> {
    if let Some(part) = active_part {
        if let Some(icon) = sample_icon_for_part(index, part) {
            return Some(icon);
        }
    }
    scene
        .shelves
        .iter()
        .flat_map(|s| s.cards.iter())
        .find_map(|c| icon_for_card(&c.icon_kind, &c.file_label))
}

fn sample_icon_for_part(index: &GraphIndex, part: &OverviewPart) -> Option<&'static str> {
    let mut fallback: Option<&'static str> = None;
    let is_primary_code_icon = |icon: &str| {
        matches!(
            icon,
            ICON_REACT
                | ICON_TYPESCRIPT
                | ICON_JAVASCRIPT
                | ICON_GO
                | ICON_RUST
                | ICON_PYTHON
                | ICON_GNUBASH
        )
    };
    if let Some(view) = index.view(&part.id) {
        for node in &view.nodes {
            if let Some(icon) = node
                .path
                .as_deref()
                .and_then(icon_path_for_file)
                .or_else(|| icon_path_for_file(&node.label))
            {
                if is_primary_code_icon(icon) {
                    return Some(icon);
                }
                fallback.get_or_insert(icon);
            }
        }
    }
    let folder = part.folder.as_str();
    if !folder.is_empty() {
        for node in index.nodes() {
            if node.id.starts_with(folder) {
                if let Some(icon) = icon_path_for_file(&node.id) {
                    if is_primary_code_icon(icon) {
                        return Some(icon);
                    }
                    fallback.get_or_insert(icon);
                }
            }
        }
    }
    fallback
}

fn preview_roles_for_part(index: &GraphIndex, part: &OverviewPart, limit: usize) -> Vec<String> {
    let Some(view) = index.view(&part.id) else {
        return Vec::new();
    };
    view.nodes
        .iter()
        .take(limit)
        .map(|vnode| {
            if let Some(idx) = index.node_index(&vnode.id) {
                plain_role_for_file(&index.nodes()[idx])
            } else {
                vnode.label.clone()
            }
        })
        .collect()
}

fn format_file_count(count: usize) -> String {
    if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

fn format_line_count(loc: u32) -> String {
    if loc == 1 {
        "1 line".to_string()
    } else {
        format!("{loc} lines")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbor_titles_that_start_alike_keep_the_end_where_they_differ() {
        let names = [
            "Web app (packages/web)",
            "Web app (packages/admin)",
            "Docs",
            "Command-line tool and its helpers",
        ];
        let titles = neighbor_titles(&names, 17);
        // A short title is not cut.
        assert_eq!(titles[2], "Docs");
        // A long one that no other title is like is cut at its end.
        assert_eq!(titles[3], "Command-line too\u{2026}");
        // The two alike ones keep their start and their own end.
        assert_eq!(titles[0], "Web app\u{2026}ages/web)");
        assert_eq!(titles[1], "Web app\u{2026}es/admin)");
        assert_ne!(titles[0], titles[1]);
        for title in &titles {
            assert!(title.chars().count() <= 17, "{title:?}");
        }
    }

    #[test]
    fn neighbor_titles_that_fit_are_left_as_they_are() {
        assert_eq!(
            neighbor_titles(&["Web app", "Web server"], 17),
            ["Web app", "Web server"]
        );
        assert!(neighbor_titles(&[], 17).is_empty());
    }
}
