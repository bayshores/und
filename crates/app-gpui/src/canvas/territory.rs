//! 4-Shelf Territory Map canvas with micro-dot drafting background, peeking
//! neighbor districts, zero-crossing parallel orthogonal fibers (`BusRoute`),
//! and pan/zoom camera.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    bounds, canvas, div, hsla, point, px, rgb, rgba, size, svg, AnyElement, Bounds, BoxShadow,
    ClickEvent, ContentMask, Corners, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Point,
    RenderImage, ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, Window,
};
use und_core::layout_territory::{
    build_territory, BusKind, BusRoute, TerritoryCard, TerritoryScene,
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

pub type CanvasUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type CardClickAction = Rc<dyn Fn(TerritoryCard, &mut Window, &mut gpui::App)>;
pub type CardHoverAction = Rc<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;
pub type PartSelectAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type LabelModeAction = Rc<dyn Fn(LabelMode, &mut Window, &mut gpui::App)>;
pub type PanDeltaAction = Rc<dyn Fn(f32, f32, &mut Window, &mut gpui::App)>;
pub type WheelZoomAction = Rc<dyn Fn(f32, &mut Window, &mut gpui::App)>;
pub type DragPointAction = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by `TerritoryCanvas` back to its host view.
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
    /// The painted map writes here where in the window it is
    /// (`StackState::painted_at`).
    pub painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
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
        "python" | "py" | "notebook" | "ipynb" => Some(ICON_PYTHON),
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

/// Generous overscan margin (logical px) for spatial card culling so panning
/// and zooming never show pop-in or clip shadows/labels.
const CARD_CULL_MARGIN: f32 = 420.0;
/// Generous overscan margin (logical px) for bus-route culling.
const ROUTE_CULL_MARGIN: f32 = 220.0;

#[derive(Clone, PartialEq, Eq, Hash)]
struct SceneCacheKey {
    graph_fp: u64,
    active_view_id: String,
    focus_id: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct MetaCacheKey {
    graph_fp: u64,
    overview_fp: u64,
    active_view_id: String,
}

#[derive(Clone)]
struct CachedNeighbor {
    view_id: String,
    title: String,
    folder_display: String,
    files: usize,
    icon: Option<&'static str>,
    preview_files: Vec<(String, Option<String>)>,
}

struct CachedTerritoryMeta {
    district_icon: Option<&'static str>,
    neighbors: Vec<CachedNeighbor>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct DotTileKey {
    dot_color: u32,
    step_px: u32,
    scale_q: u32,
}

struct CachedDotTile {
    image: Arc<RenderImage>,
    tile_logical: f32,
    q_step: f32,
}

const SCENE_CACHE_MAX: usize = 8;
const META_CACHE_MAX: usize = 8;
const DOT_TILE_CACHE_MAX: usize = 16;

thread_local! {
    static TERRITORY_SCENE_CACHE: RefCell<HashMap<SceneCacheKey, Option<Rc<TerritoryScene>>>> =
        RefCell::new(HashMap::new());
    static TERRITORY_META_CACHE: RefCell<HashMap<MetaCacheKey, Rc<CachedTerritoryMeta>>> =
        RefCell::new(HashMap::new());
    static DOT_TILE_CACHE: RefCell<HashMap<DotTileKey, Rc<CachedDotTile>>> =
        RefCell::new(HashMap::new());
}

fn graph_fingerprint(index: &GraphIndex) -> u64 {
    let mut h = DefaultHasher::new();
    let nodes = index.nodes();
    (nodes.as_ptr() as usize).hash(&mut h);
    nodes.len().hash(&mut h);
    index.edges().len().hash(&mut h);
    index.parts().len().hash(&mut h);
    if let Some(first) = nodes.first() {
        first.id.hash(&mut h);
        index.body_hash(0).hash(&mut h);
    }
    if nodes.len() > 2 {
        let mid = nodes.len() / 2;
        nodes[mid].id.hash(&mut h);
        index.body_hash(mid).hash(&mut h);
    }
    if let Some(last) = nodes.last() {
        let last_idx = nodes.len() - 1;
        last.id.hash(&mut h);
        index.body_hash(last_idx).hash(&mut h);
    }
    h.finish()
}

fn overview_fingerprint(overview: &Overview) -> u64 {
    let mut h = DefaultHasher::new();
    overview.parts.len().hash(&mut h);
    for part in &overview.parts {
        part.id.hash(&mut h);
        part.folder.hash(&mut h);
        part.files.hash(&mut h);
    }
    h.finish()
}

fn cached_territory_scene(
    index: &GraphIndex,
    graph_fp: u64,
    active_view_id: &str,
    focus_id: Option<&str>,
) -> Option<Rc<TerritoryScene>> {
    let key = SceneCacheKey {
        graph_fp,
        active_view_id: active_view_id.to_string(),
        focus_id: focus_id.map(ToOwned::to_owned),
    };
    if let Some(hit) = TERRITORY_SCENE_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return hit;
    }
    #[cfg(test)]
    crate::perf_counters::record_build_territory();
    let built = build_territory(index, active_view_id, focus_id).map(Rc::new);
    TERRITORY_SCENE_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() >= SCENE_CACHE_MAX {
            map.clear();
        }
        map.insert(key, built.clone());
    });
    built
}

fn cached_territory_meta(
    index: &GraphIndex,
    overview: &Overview,
    graph_fp: u64,
    active_view_id: &str,
    active_part: Option<&OverviewPart>,
    scene: &TerritoryScene,
) -> Rc<CachedTerritoryMeta> {
    let key = MetaCacheKey {
        graph_fp,
        overview_fp: overview_fingerprint(overview),
        active_view_id: active_view_id.to_string(),
    };
    if let Some(hit) = TERRITORY_META_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return hit;
    }
    let district_icon = district_icon_for_scene(index, active_part, scene);
    let active_base = active_view_id
        .split_once('|')
        .map(|(head, _)| head)
        .unwrap_or(active_view_id);
    let neighbor_parts: Vec<&OverviewPart> = overview
        .parts
        .iter()
        .filter(|part| part.id != active_base && part.files > 0)
        .take(3)
        .collect();
    let names: Vec<String> = neighbor_parts
        .iter()
        .map(|part| crate::canvas::overview::shown_part_name(part))
        .collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let titles = neighbor_titles(&name_refs, NEIGHBOR_TITLE_CHARS);
    let neighbors: Vec<CachedNeighbor> = neighbor_parts
        .into_iter()
        .zip(titles)
        .map(|(part, title)| {
            let folder_display = if part.folder.is_empty() {
                "top folder".to_string()
            } else {
                part.folder.trim_end_matches('/').to_string()
            };
            CachedNeighbor {
                view_id: part.id.clone(),
                title,
                folder_display,
                files: part.files,
                icon: sample_icon_for_part(index, part),
                preview_files: preview_roles_for_part(index, part, 4),
            }
        })
        .collect();
    let meta = Rc::new(CachedTerritoryMeta {
        district_icon,
        neighbors,
    });
    TERRITORY_META_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() >= META_CACHE_MAX {
            map.clear();
        }
        map.insert(key, Rc::clone(&meta));
    });
    meta
}

/// Renders the full interactive 4-Shelf Territory Map workspace.
pub fn render_territory_canvas(
    props: TerritoryCanvasProps<'_>,
    callbacks: TerritoryCallbacks,
) -> AnyElement {
    let theme = props.theme;
    // When no card is clicked yet, hovering any card previews its live fibers.
    let focus_id = props.selected_file_id.or(props.hovered_card_id);
    let graph_fp = graph_fingerprint(props.index);
    let scene = cached_territory_scene(props.index, graph_fp, props.active_view_id, focus_id);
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
                    .child("nothing in this folder is on the map yet"),
            )
            .into_any_element();
    };

    let active_part = find_active_part(props.overview, props.active_view_id);
    let meta = cached_territory_meta(
        props.index,
        props.overview,
        graph_fp,
        props.active_view_id,
        active_part,
        &scene,
    );
    let district_icon = meta.district_icon;
    let file_count = active_part
        .map(|p| p.files)
        .unwrap_or_else(|| scene.shelves.iter().map(|s| s.cards.len()).sum());
    let folder_subtitle = active_part
        .map(|p| p.folder.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());

    let has_neighbor_rail = !is_compact && props.overview.parts.len() > 1;
    let neighbor_rail = has_neighbor_rail.then(|| {
        render_neighbor_districts(
            &meta.neighbors,
            theme,
            Rc::clone(&callbacks.on_select_neighbor_part),
        )
    });

    let parent_view = props.active_view_id.split_once('|').map(|(head, _)| {
        let parent_name = active_part
            .map(crate::canvas::overview::shown_part_name)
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
            theme,
            &callbacks,
        )
    } else {
        render_spatial_territory(
            Rc::clone(&scene),
            district_icon,
            folder_subtitle.as_deref(),
            file_count,
            parent_view
                .as_ref()
                .map(|(id, name)| (id.as_str(), name.as_str())),
            props.label_mode,
            props.hovered_target_id,
            props.camera,
            props.painted_at.clone(),
            has_neighbor_rail,
            theme,
            &callbacks,
        )
    };

    let bottom_legend = render_fiber_legend(theme);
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
    let painted_at = props.painted_at.clone();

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
                    painted_at.set(Some(vp_bounds));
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

/// Builds or fetches a cached BGRA `RenderImage` tile of `k × k` micro-dots
/// aligned to exact physical pixels so tiling across the viewport produces a
/// pixel-exact drafting grid in ~12–64 `paint_image` calls instead of thousands
/// of per-dot `paint_quad` calls.
fn dot_grid_tile(dot_color: u32, step: f32, scale: f32) -> Rc<CachedDotTile> {
    let scale = scale.max(1.0);
    let step_px = (step * scale).round().max(1.0) as u32;
    let scale_q = (scale * 100.0).round() as u32;
    let key = DotTileKey {
        dot_color,
        step_px,
        scale_q,
    };
    if let Some(hit) = DOT_TILE_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return hit;
    }

    let q_step = step_px as f32 / scale;
    let tile_dots = (256.0 / q_step).round().clamp(6.0, 20.0) as u32;
    let dim_px = tile_dots * step_px;
    let tile_logical = tile_dots as f32 * q_step;

    // `dot_color` is 0xRRGGBBAA (matching GPUI `rgba(dot_color)`).
    // GPUI 0.2.2 `RenderImage` expects BGRA pixel order.
    let r = ((dot_color >> 24) & 0xff) as u8;
    let g = ((dot_color >> 16) & 0xff) as u8;
    let b = ((dot_color >> 8) & 0xff) as u8;
    let a = (dot_color & 0xff) as u8;

    let dot_px = 1.5 * scale;
    let mut pixels = vec![0u8; (dim_px as usize) * (dim_px as usize) * 4];
    let cover_limit = (dot_px.ceil() as u32).min(step_px);

    for row in 0..tile_dots {
        let base_y = row * step_px;
        for col in 0..tile_dots {
            let base_x = col * step_px;
            for dy in 0..cover_limit {
                let cov_y = ((dy as f32 + 1.0).min(dot_px) - dy as f32).clamp(0.0, 1.0);
                if cov_y <= 0.0 {
                    continue;
                }
                let py = base_y + dy;
                if py >= dim_px {
                    continue;
                }
                for dx in 0..cover_limit {
                    let cov_x = ((dx as f32 + 1.0).min(dot_px) - dx as f32).clamp(0.0, 1.0);
                    let alpha = (a as f32 * cov_x * cov_y).round() as u8;
                    if alpha == 0 {
                        continue;
                    }
                    let px_idx = base_x + dx;
                    if px_idx >= dim_px {
                        continue;
                    }
                    let off = ((py as usize) * (dim_px as usize) + (px_idx as usize)) * 4;
                    pixels[off] = b;
                    pixels[off + 1] = g;
                    pixels[off + 2] = r;
                    pixels[off + 3] = alpha;
                }
            }
        }
    }

    let bgra = image::RgbaImage::from_raw(dim_px, dim_px, pixels)
        .expect("dot grid tile buffer matches dim_px * dim_px * 4");
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
    let tile = Rc::new(CachedDotTile {
        image,
        tile_logical,
        q_step,
    });

    DOT_TILE_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() >= DOT_TILE_CACHE_MAX {
            map.clear();
        }
        map.insert(key, Rc::clone(&tile));
    });
    tile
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
    if width <= 0.0 || height <= 0.0 || (dot_color & 0xff) == 0 {
        return;
    }

    let tile = dot_grid_tile(dot_color, step, window.scale_factor());
    let ox = pan_x.rem_euclid(tile.q_step);
    let oy = pan_y.rem_euclid(tile.q_step);
    let tile_w = tile.tile_logical;

    window.with_content_mask(Some(ContentMask { bounds: vp_bounds }), |window| {
        let mut y = oy;
        while y < height {
            let mut x = ox;
            while x < width {
                let target = bounds(
                    point(vp_bounds.origin.x + px(x), vp_bounds.origin.y + px(y)),
                    size(px(tile_w), px(tile_w)),
                );
                #[cfg(test)]
                crate::perf_counters::record_quad();
                let _ = window.paint_image(
                    target,
                    Corners::default(),
                    Arc::clone(&tile.image),
                    0,
                    false,
                );
                x += tile_w;
            }
            y += tile_w;
        }
    });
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
    neighbors: &[CachedNeighbor],
    theme: &ThemeTokens,
    on_select: PartSelectAction,
) -> AnyElement {
    let cards = neighbors
        .iter()
        .enumerate()
        .map(|(idx, neighbor)| {
            let view_id = neighbor.view_id.clone();
            let cb = Rc::clone(&on_select);
            let icon = neighbor.icon;
            let title = neighbor.title.clone();
            let folder_display = neighbor.folder_display.clone();
            let preview_files = neighbor.preview_files.clone();
            let files = neighbor.files;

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
                                .child(format_file_count(files)),
                        ),
                )
                .child(div().flex().flex_col().gap(px(6.0)).pt(px(4.0)).children(
                    preview_files.into_iter().map(|(label, file)| {
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.5))
                                    .text_color(rgb(theme.text_muted))
                                    .child(label),
                            )
                            .children(file.map(|file| {
                                div()
                                    .truncate()
                                    .font_family(FONT_MONO_FAMILY)
                                    .text_size(px(10.5))
                                    .text_color(rgb(theme.text_muted))
                                    .child(file)
                            }))
                    }),
                ))
        })
        .collect::<Vec<_>>();

    div()
        .flex_shrink_0()
        .h_full()
        .pl(px(14.0))
        .pt(px(UNDER_VIEW_SWITCH))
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
    scene: Rc<TerritoryScene>,
    district_icon: Option<&'static str>,
    folder_subtitle: Option<&str>,
    file_count: usize,
    parent_view: Option<(&str, &str)>,
    label_mode: LabelMode,
    hovered_target_id: Option<&str>,
    camera: CameraState,
    painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    has_neighbor_rail: bool,
    theme: &ThemeTokens,
    callbacks: &TerritoryCallbacks,
) -> AnyElement {
    let zoom = camera
        .zoom
        .clamp(CameraState::MIN_ZOOM, CameraState::MAX_ZOOM);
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

    // Share the memoized `Rc<TerritoryScene>` with the paint closure (zero route cloning).
    let scene_for_paint = Rc::clone(&scene);
    let painted_at_for_routes = Rc::clone(&painted_at);
    let incoming_color = theme.accent_incoming;
    let outgoing_color = theme.accent_outgoing;
    let hovered_owned = hovered_target_id.map(ToOwned::to_owned);

    let inner_w = scene_w.max(640.0);
    let sheet_w = inner_w + 36.0;

    // Conservative visible region in inner-canvas coordinates with generous
    // overscan (`CARD_CULL_MARGIN`) so panning/zooming never causes pop-in.
    let cull_rect: Option<(f32, f32, f32, f32)> = painted_at.get().and_then(|vp| {
        let vp_w = f32::from(vp.size.width);
        let vp_h = f32::from(vp.size.height);
        if vp_w <= 0.0 || vp_h <= 0.0 {
            return None;
        }
        let rail_w = if has_neighbor_rail { 162.0 } else { 0.0 };
        let avail_w = (vp_w - rail_w).max(0.0);
        let inner_x0 = (avail_w - sheet_w) / 2.0 + 18.0 + camera.pan_x;
        let inner_y0 = UNDER_VIEW_SWITCH + 18.0 + 46.0 + 8.0 + camera.pan_y;
        Some((
            -inner_x0 - CARD_CULL_MARGIN,
            avail_w - inner_x0 + CARD_CULL_MARGIN,
            -inner_y0 - CARD_CULL_MARGIN,
            vp_h - inner_y0 + CARD_CULL_MARGIN,
        ))
    });

    let mut positioned_elements: Vec<AnyElement> = Vec::new();
    let shared_names = names_there_twice(
        scene
            .shelves
            .iter()
            .flat_map(|shelf| shelf.cards.iter())
            .map(|card| card_name(card, label_mode)),
    );

    for shelf in &scene.shelves {
        // Shelf heading placed right above its cards.
        let heading_x = (shelf.x + 14.0) * zoom;
        let heading_y = (shelf.y + 6.0) * zoom;
        let heading_visible = cull_rect.is_none_or(|(x0, x1, y0, y1)| {
            heading_x + 280.0 * zoom >= x0
                && heading_x <= x1
                && heading_y + 28.0 * zoom >= y0
                && heading_y <= y1
        });
        if heading_visible {
            positioned_elements.push(
                div()
                    .absolute()
                    .left(px(heading_x))
                    .top(px(heading_y))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px((12.0 * zoom).clamp(10.5, 16.0)))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_muted))
                    .child(shelf.title)
                    .into_any_element(),
            );
        }

        for card in &shelf.cards {
            let keep_pinned = card.selected || card.connected.is_some();
            if !keep_pinned {
                if let Some((x0, x1, y0, y1)) = cull_rect {
                    let cx0 = card.x * zoom;
                    let cy0 = card.y * zoom;
                    let cx1 = cx0 + card.width * zoom;
                    let cy1 = cy0 + card.height * zoom;
                    if cx1 < x0 || cx0 > x1 || cy1 < y0 || cy0 > y1 {
                        continue;
                    }
                }
            }
            positioned_elements.push(render_spatial_card(
                card,
                shared_names.contains(card_name(card, label_mode)),
                has_selection,
                label_mode,
                zoom,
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
        theme,
        Rc::clone(&callbacks.on_toggle_label_mode),
        Rc::clone(&callbacks.on_select_neighbor_part),
    );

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
                            paint_bus_routes(
                                canvas_bounds,
                                painted_at_for_routes.get(),
                                &scene_for_paint.routes,
                                zoom,
                                incoming_color,
                                outgoing_color,
                                hovered_owned.as_deref(),
                                window,
                            );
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
        .pt(px(UNDER_VIEW_SWITCH))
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

/// How far below the top of the picture a Flat map starts: under the
/// "3D / Flat" switch, which lies over the picture's top right corner
/// (14 from the top, 32 high).
const UNDER_VIEW_SWITCH: f32 = 56.0;

/// The name a card shows first.
fn card_name(card: &TerritoryCard, label_mode: LabelMode) -> &str {
    match label_mode {
        LabelMode::PlainEnglish => &card.plain_label,
        LabelMode::FileNames => &card.file_label,
    }
}

/// The names that more than one of these carries.
fn names_there_twice<'a>(names: impl IntoIterator<Item = &'a str>) -> BTreeSet<&'a str> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for name in names {
        *count.entry(name).or_default() += 1;
    }
    count
        .into_iter()
        .filter(|(_, times)| *times > 1)
        .map(|(name, _)| name)
        .collect()
}

/// A list of plain names, each with the file it stands for (`name`,
/// `path`). A name that is there twice would read as one file listed
/// twice, so each of the two gets its file name to show with it:
/// "Project Manifest" with "package.json". When the file names are the
/// same too, it gets the path. A name that is there once gets nothing.
fn files_of_names_listed_twice(files: &[(String, String)]) -> Vec<Option<String>> {
    let file_name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let twice = names_there_twice(files.iter().map(|(name, _)| name.as_str()));
    let with_file_name: Vec<String> = files
        .iter()
        .map(|(name, path)| format!("{name}\n{}", file_name(path)))
        .collect();
    let still_twice = names_there_twice(with_file_name.iter().map(String::as_str));
    files
        .iter()
        .zip(&with_file_name)
        .map(|((name, path), both)| {
            if !twice.contains(name.as_str()) {
                None
            } else if still_twice.contains(both.as_str()) {
                Some(path.clone())
            } else {
                Some(file_name(path))
            }
        })
        .collect()
}

/// Renders one card at its exact `TerritoryCard` world coordinates.
#[allow(clippy::too_many_arguments)]
fn render_spatial_card(
    card: &TerritoryCard,
    shares_its_name: bool,
    has_selection: bool,
    label_mode: LabelMode,
    zoom: f32,
    theme: &ThemeTokens,
    on_click: CardClickAction,
    on_hover: CardHoverAction,
) -> AnyElement {
    let icon_path = icon_for_card(&card.icon_kind, &card.file_label);
    let primary_text = card_name(card, label_mode).to_string();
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
    let elevated = card.selected || card.connected.is_some();
    let dimmed = has_selection && !card.selected && card.connected.is_none();

    let border_col = if card.selected {
        rgba(theme.border_strong)
    } else if card.connected.is_some() {
        rgba(theme.border_subtle)
    } else {
        rgba(0x0000_0000)
    };

    let bg_col = if card.selected {
        rgb(theme.surface_elevated)
    } else if elevated {
        rgb(theme.surface_sheet)
    } else {
        rgba(0x0000_0000)
    };

    // Two cards with one name both show their second line, so they can be
    // told apart before one of them is selected.
    let show_sub_label = card.selected || shares_its_name;
    let bold_label = card.selected || card.connected.is_some();

    let text_col = if bold_label {
        rgb(theme.text_primary)
    } else if dimmed {
        rgb(theme.text_muted)
    } else {
        rgb(theme.text_secondary)
    };

    let right_meta = if card.opens.is_some() {
        Some(format_file_count(card.weight))
    } else if card.selected || card.connected.is_some() {
        card.loc.map(format_line_count)
    } else {
        None
    };

    let card_clone = card.clone();
    let card_id = SharedString::from(format!("territory-card-{}", card.id));
    let font_size = (13.0 * zoom).clamp(11.5, 16.0);
    let sub_font_size = (11.0 * zoom).clamp(10.0, 13.5);
    let icon_sz = (15.0 * zoom).clamp(12.0, 20.0);

    let hover_id = card.id.clone();
    let container = div()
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
        })
        .cursor_pointer()
        .hover(|s| {
            s.bg(rgb(theme.surface_elevated))
                .border_color(rgba(theme.border_strong))
        })
        .active(|s| s.opacity(0.82))
        .on_hover(move |hovered, window, cx| {
            if *hovered {
                on_hover(Some(hover_id.clone()), window, cx);
            } else {
                on_hover(None, window, cx);
            }
        })
        .on_click(move |_: &ClickEvent, window, cx| {
            cx.stop_propagation();
            on_click(card_clone.clone(), window, cx);
        });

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
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::NORMAL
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

/// Responsive `< 1200px` stacked shelf fallback so narrow windows stay crisp and scrollable.
#[allow(clippy::too_many_arguments)]
fn render_stacked_territory(
    scene: &TerritoryScene,
    district_icon: Option<&'static str>,
    folder_subtitle: Option<&str>,
    file_count: usize,
    parent_view: Option<(&str, &str)>,
    label_mode: LabelMode,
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
        theme,
        Rc::clone(&callbacks.on_toggle_label_mode),
        Rc::clone(&callbacks.on_select_neighbor_part),
    );

    let shelf_blocks = scene
        .shelves
        .iter()
        .map(|shelf| {
            let rows = shelf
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
                    let elevated = card.selected || card.connected.is_some();
                    let dimmed = has_selection && !elevated;
                    let row_bg = if card.selected {
                        rgb(theme.surface_elevated)
                    } else if card.connected.is_some() {
                        rgb(theme.surface_sheet)
                    } else {
                        rgba(0x0000_0000)
                    };
                    let row_border = if card.selected {
                        rgba(theme.border_strong)
                    } else if card.connected.is_some() {
                        rgba(theme.border_subtle)
                    } else {
                        rgba(0x0000_0000)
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
                                            FontWeight::BOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if dimmed {
                                            rgb(theme.text_muted)
                                        } else {
                                            rgb(theme.text_primary)
                                        })
                                        .child(primary),
                                ),
                        )
                        .children(card.loc.map(|loc| {
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(format_line_count(loc))
                        }))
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
                        .font_weight(FontWeight::NORMAL)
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
        .pt(px(UNDER_VIEW_SWITCH))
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
    theme: &ThemeTokens,
    on_toggle_mode: LabelModeAction,
    on_select_parent: PartSelectAction,
) -> AnyElement {
    let cb_plain = Rc::clone(&on_toggle_mode);
    let cb_files = on_toggle_mode;
    let back_to_parent = parent_view.map(|(parent_id, parent_name)| {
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
            .font_weight(FontWeight::NORMAL)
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
            .child(format!("all of {parent_name}"))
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
            "plain words",
            label_mode == LabelMode::PlainEnglish,
            theme,
            move |w, cx| cb_plain(LabelMode::PlainEnglish, w, cx),
        ))
        .child(render_mode_pill(
            "label-mode-files",
            "file names",
            label_mode == LabelMode::FileNames,
            theme,
            move |w, cx| cb_files(LabelMode::FileNames, w, cx),
        ));

    let subtitle_children: Vec<AnyElement> = {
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
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active {
            rgb(theme.text_primary)
        } else {
            rgb(theme.text_secondary)
        })
        .active(|s| s.opacity(0.78))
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
    } else {
        btn = btn.hover(|s| {
            s.bg(rgba(theme.control_hover_bg))
                .text_color(rgb(theme.text_primary))
        });
    }
    btn.into_any_element()
}

/// Paints rounded zero-crossing orthogonal parallel fibers via GPUI `PathBuilder`,
/// culling offscreen routes with a generous margin and batching all non-pulsed
/// routes of each `BusKind` into a single `PathBuilder` stroke (2 draw calls).
#[allow(clippy::too_many_arguments)]
fn paint_bus_routes(
    canvas_bounds: Bounds<Pixels>,
    vp_bounds: Option<Bounds<Pixels>>,
    routes: &[BusRoute],
    zoom: f32,
    incoming_color: u32,
    outgoing_color: u32,
    hovered_target_id: Option<&str>,
    window: &mut Window,
) {
    if routes.is_empty() {
        return;
    }
    let ox = f32::from(canvas_bounds.origin.x);
    let oy = f32::from(canvas_bounds.origin.y);
    let corner_radius = (8.0 * zoom).clamp(4.0, 12.0);
    let base_stroke_w = (1.8 * zoom).clamp(1.3, 2.8);
    let pulsed_stroke_w = (2.8 * zoom).clamp(2.2, 4.0);

    let cull = vp_bounds.and_then(|vp| {
        let w = f32::from(vp.size.width);
        let h = f32::from(vp.size.height);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let vx0 = f32::from(vp.origin.x);
        let vy0 = f32::from(vp.origin.y);
        Some((
            vx0 - ROUTE_CULL_MARGIN,
            vx0 + w + ROUTE_CULL_MARGIN,
            vy0 - ROUTE_CULL_MARGIN,
            vy0 + h + ROUTE_CULL_MARGIN,
        ))
    });

    let mut incoming_batch = PathBuilder::stroke(px(base_stroke_w));
    let mut incoming_any = false;
    let mut outgoing_batch = PathBuilder::stroke(px(base_stroke_w));
    let mut outgoing_any = false;
    let mut pulsed: Vec<(&BusRoute, u32)> = Vec::new();
    let mut pts: Vec<(f32, f32)> = Vec::new();

    for route in routes {
        if route.points.len() < 2 {
            continue;
        }
        pts.clear();
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        for &(x, y) in &route.points {
            let sx = ox + x * zoom;
            let sy = oy + y * zoom;
            min_x = min_x.min(sx);
            max_x = max_x.max(sx);
            min_y = min_y.min(sy);
            max_y = max_y.max(sy);
            pts.push((sx, sy));
        }
        if let Some((cx0, cx1, cy0, cy1)) = cull {
            if max_x < cx0 || min_x > cx1 || max_y < cy0 || min_y > cy1 {
                continue;
            }
        }

        let color_hex = match route.kind {
            BusKind::UsedBy => incoming_color,
            BusKind::Uses => outgoing_color,
        };
        let is_pulsed =
            hovered_target_id.is_some_and(|target| route.from == target || route.to == target);
        if is_pulsed {
            pulsed.push((route, color_hex));
            continue;
        }
        match route.kind {
            BusKind::UsedBy => {
                append_rounded_polyline(&mut incoming_batch, &pts, corner_radius);
                incoming_any = true;
            }
            BusKind::Uses => {
                append_rounded_polyline(&mut outgoing_batch, &pts, corner_radius);
                outgoing_any = true;
            }
        }
    }

    if incoming_any {
        if let Ok(path) = incoming_batch.build() {
            window.paint_path(path, rgb(incoming_color));
        }
    }
    if outgoing_any {
        if let Ok(path) = outgoing_batch.build() {
            window.paint_path(path, rgb(outgoing_color));
        }
    }

    for (route, color_hex) in pulsed {
        pts.clear();
        pts.extend(
            route
                .points
                .iter()
                .map(|&(x, y)| (ox + x * zoom, oy + y * zoom)),
        );
        if let Some(glow) = build_rounded_polyline(&pts, corner_radius, 6.0) {
            let glow_rgba = (color_hex << 8) | 0x44;
            window.paint_path(glow, rgba(glow_rgba));
        }
        if let Some(path) = build_rounded_polyline(&pts, corner_radius, pulsed_stroke_w) {
            window.paint_path(path, rgb(color_hex));
        }
    }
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
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme.text_secondary))
                .child(label),
        )
}

/// Appends one rounded orthogonal polyline subpath into `builder`.
fn append_rounded_polyline(builder: &mut PathBuilder, pts: &[(f32, f32)], corner_radius: f32) {
    if pts.len() < 2 {
        return;
    }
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
    append_rounded_polyline(&mut builder, pts, corner_radius);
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
pub(crate) const USED_BY_WORDS: &str = "files that use it";
pub(crate) const USES_WORDS: &str = "files it uses";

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
                .font_weight(FontWeight::BOLD)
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
                .font_weight(FontWeight::NORMAL)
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
                .font_weight(FontWeight::BOLD)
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
                .font_weight(FontWeight::NORMAL)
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

/// The first files of a part for its side card: the plain name of each,
/// and its file when two of them have one name.
fn preview_roles_for_part(
    index: &GraphIndex,
    part: &OverviewPart,
    limit: usize,
) -> Vec<(String, Option<String>)> {
    let Some(view) = index.view(&part.id) else {
        return Vec::new();
    };
    let files: Vec<(String, String)> = view
        .nodes
        .iter()
        .take(limit)
        .map(|vnode| {
            let name = if let Some(idx) = index.node_index(&vnode.id) {
                plain_role_for_file(&index.nodes()[idx])
            } else {
                vnode.label.clone()
            };
            (name, vnode.id.clone())
        })
        .collect();
    let told = files_of_names_listed_twice(&files);
    files.into_iter().map(|(name, _)| name).zip(told).collect()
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
    fn a_name_that_two_cards_carry_is_found() {
        let twice = names_there_twice(["Data Loader", "Scans", "Data Loader", "App Entry"]);
        assert_eq!(twice.into_iter().collect::<Vec<_>>(), ["Data Loader"]);
        assert!(names_there_twice(["Scans", "App Entry"]).is_empty());
    }

    #[test]
    fn a_name_listed_twice_shows_its_file() {
        let files = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(name, path)| (name.to_string(), path.to_string()))
                .collect()
        };
        let some = |file: &str| Some(file.to_string());
        // A name that is there once gets nothing.
        assert_eq!(
            files_of_names_listed_twice(&files(&[
                ("Project Manifest", "package.json"),
                ("Project Manifest", "backend/pyproject.toml"),
                ("Lint Rules", ".eslintrc.json"),
            ])),
            [some("package.json"), some("pyproject.toml"), None]
        );
        // The same file name in two folders: the path tells them apart.
        assert_eq!(
            files_of_names_listed_twice(&files(&[
                ("Package Entry", "app/__init__.py"),
                ("Package Entry", "app/api/__init__.py"),
            ])),
            [some("app/__init__.py"), some("app/api/__init__.py")]
        );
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
