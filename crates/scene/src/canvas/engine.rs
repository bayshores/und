//! Headless 3D isometric Parts/Feature/Commands scene engine producing exact
//! `SceneFrame` (`Vec<DrawOp>` + `Vec<HitRegion>`) for Web HTML5 Canvas and tests.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use und_core::commands::Commands;
use und_core::explain::Explained;
use und_core::layout_building::build_feature_building;
use und_core::layout_commands::build_commands_scene;
use und_core::layout_features::build_feature_strips;
use und_core::layout_islands::build_feature_islands;
use und_core::layout_parts::{build_parts, layout_general, BlockRef, Box3, GroundSide, PartsScene};
use und_core::requests::Requests;
use und_core::view::GraphIndex;

use crate::canvas::camera::{FrameView, StackCamera, FIRST_CAMERA};
use crate::canvas::colors::{brighten, faces_of, faded, PartsColors};
use crate::canvas::draw_op::{
    CursorKind, DrawOp, HeadlinePiece, HitRegion, HitTarget, SceneFrame, SceneStats,
};
use crate::canvas::motion;
use crate::theme::ThemeTokens;
use crate::types::{point, size, Bounds, FontWeight, Hsla, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutKind {
    #[default]
    Exact,
    Strips,
    Islands,
    Building,
    Commands,
}

impl LayoutKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Strips => "strips",
            Self::Islands => "islands",
            Self::Building => "building",
            Self::Commands => "commands",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordingKind {
    #[default]
    Plain,
    Programmer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabFocus {
    #[default]
    Map,
    Story,
    Quiz,
    Changes,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WalkStop {
    pub file: String,
    pub symbol: Option<String>,
    pub line: u32,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WalkOverlay {
    pub active: bool,
    pub title: String,
    pub stops: Vec<WalkStop>,
    pub current: usize,
    pub bridge_index: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QuizChoiceBadge {
    pub index: usize,
    pub letter: String,
    pub file: String,
    pub symbol: Option<String>,
    pub state: QuizBadgeState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuizBadgeState {
    #[default]
    Idle,
    Selected,
    Correct,
    Wrong,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ChangesOverlay {
    pub active: bool,
    pub modified: BTreeSet<String>,
    pub added: BTreeSet<String>,
    pub deleted: BTreeSet<String>,
    pub callers: BTreeSet<String>,
    pub focused_file: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LightsOverlay {
    pub active: bool,
    /// Features whose lights are ON (by feature index).
    pub lit_features: BTreeSet<usize>,
    /// Files whose code changed since the user understood them (gold dim ring).
    pub dimmed_files: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentBadge {
    pub file: String,
    pub agent: String,
    pub action: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScreenPost {
    pub id: i64,
    pub file: String,
    pub symbol: String,
    pub url: String,
    pub stale: bool,
}

/// Resolved metadata for a single block so hit-testing and overlays stay O(1).
#[derive(Clone, Debug)]
struct BlockMeta {
    file: String,
    symbol: String,
    line: u32,
}

/// Complete stateful 3D scene engine for one open project.
pub struct SceneEngine {
    pub scene: Option<PartsScene>,
    pub layout: LayoutKind,
    pub wording: WordingKind,
    pub camera: StackCamera,
    pub tab: TabFocus,
    pub hovered: Option<HitTarget>,
    pub selected: Option<HitTarget>,
    pub pressed: bool,
    pub dragging: bool,
    pub walk: WalkOverlay,
    pub story_files: BTreeSet<String>,
    pub quiz_badges: Vec<QuizChoiceBadge>,
    pub changes: ChangesOverlay,
    pub lights: LightsOverlay,
    pub pack_files: BTreeSet<String>,
    pub agent_badges: Vec<AgentBadge>,
    pub screens: Vec<ScreenPost>,
    pub project_name: String,
    pub reduce_motion: bool,
    pub headline: String,
    pub subtitle: Option<String>,
    block_meta: BTreeMap<BlockRef, BlockMeta>,
    slab_files: BTreeMap<(usize, usize), String>,
    bridge_files: BTreeMap<usize, (String, String)>,
    feature_names: BTreeMap<usize, String>,
    last_hits: Vec<HitRegion>,
    last_t: Option<f32>,
    block_lift_springs: BTreeMap<BlockRef, motion::Spring>,
    bridge_lift_springs: BTreeMap<usize, motion::Spring>,
}

impl SceneEngine {
    pub fn build(
        index: &GraphIndex,
        requests: &Requests,
        commands: Option<&Commands>,
        explained: Option<&Explained>,
        preferred_layout: LayoutKind,
    ) -> Self {
        let mut engine = Self {
            scene: None,
            layout: preferred_layout,
            wording: WordingKind::Plain,
            camera: FIRST_CAMERA,
            tab: TabFocus::Map,
            hovered: None,
            selected: None,
            pressed: false,
            dragging: false,
            walk: WalkOverlay::default(),
            story_files: BTreeSet::new(),
            quiz_badges: Vec::new(),
            changes: ChangesOverlay::default(),
            lights: LightsOverlay::default(),
            pack_files: BTreeSet::new(),
            agent_badges: Vec::new(),
            screens: Vec::new(),
            project_name: String::new(),
            reduce_motion: false,
            headline: String::new(),
            subtitle: None,
            block_meta: BTreeMap::new(),
            slab_files: BTreeMap::new(),
            bridge_files: BTreeMap::new(),
            feature_names: BTreeMap::new(),
            last_hits: Vec::new(),
            last_t: None,
            block_lift_springs: BTreeMap::new(),
            bridge_lift_springs: BTreeMap::new(),
        };
        engine.rebuild_scene(index, requests, commands, explained, preferred_layout);
        engine
    }

    pub fn rebuild_scene(
        &mut self,
        index: &GraphIndex,
        requests: &Requests,
        commands: Option<&Commands>,
        explained: Option<&Explained>,
        preferred: LayoutKind,
    ) {
        let name_depth = |f: &und_core::explain::Feature| -> f32 {
            let lines = ((f.name.len() as f32) / 18.0).ceil().max(1.0);
            24.0 + lines * 20.0
        };

        let (resolved_layout, scene) = match (preferred, explained) {
            (LayoutKind::Strips, Some(exp)) if !exp.features.is_empty() => {
                if let Ok(s) = build_feature_strips(index, requests, exp, &name_depth) {
                    (LayoutKind::Strips, Some(s))
                } else {
                    fallback_scene(index, requests, commands)
                }
            }
            (LayoutKind::Islands, Some(exp)) if !exp.features.is_empty() => {
                if let Ok(s) = build_feature_islands(index, requests, exp, &name_depth) {
                    (LayoutKind::Islands, Some(s))
                } else {
                    fallback_scene(index, requests, commands)
                }
            }
            (LayoutKind::Building, Some(exp)) if !exp.features.is_empty() => {
                if let Ok(s) = build_feature_building(index, exp, &name_depth) {
                    (LayoutKind::Building, Some(s))
                } else {
                    fallback_scene(index, requests, commands)
                }
            }
            (LayoutKind::Commands, _) => {
                if let Some(cmds) = commands {
                    if let Ok(s) = build_commands_scene(index, cmds) {
                        (LayoutKind::Commands, Some(s))
                    } else {
                        fallback_scene(index, requests, commands)
                    }
                } else {
                    fallback_scene(index, requests, commands)
                }
            }
            _ => fallback_scene(index, requests, commands),
        };

        self.layout = resolved_layout;
        self.block_meta.clear();
        self.slab_files.clear();
        self.bridge_files.clear();
        self.feature_names.clear();
        self.block_lift_springs.clear();
        self.bridge_lift_springs.clear();
        self.last_t = None;

        if let Some(exp) = explained {
            for (i, feat) in exp.features.iter().enumerate() {
                self.feature_names.insert(i, feat.name.clone());
            }
        }

        if let Some(ref s) = scene {
            let nodes = index.nodes();
            for (gi, g) in s.grounds.iter().enumerate() {
                for (si, slab) in g.slabs.iter().enumerate() {
                    let file_path = nodes
                        .get(slab.file)
                        .and_then(|n| n.path.clone())
                        .unwrap_or_default();
                    let short_file = file_path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&file_path)
                        .to_string();
                    self.slab_files.insert((gi, si), file_path.clone());
                    for (bi, block) in slab.blocks.iter().enumerate() {
                        let (symbol, line) = nodes
                            .get(block.node)
                            .map(|n| (n.name.clone(), n.start_line.unwrap_or(1)))
                            .unwrap_or_else(|| (short_file.clone(), 1));
                        self.block_meta.insert(
                            BlockRef {
                                ground: gi,
                                slab: si,
                                block: bi,
                            },
                            BlockMeta {
                                file: file_path.clone(),
                                symbol,
                                line,
                            },
                        );
                    }
                }
            }
            for (bi, br) in s.bridges.iter().enumerate() {
                let from_path = nodes
                    .get(br.from.file)
                    .and_then(|n| n.path.clone())
                    .unwrap_or_default();
                let to_path = nodes
                    .get(br.to.file)
                    .and_then(|n| n.path.clone())
                    .unwrap_or_default();
                self.bridge_files.insert(bi, (from_path, to_path));
            }

            self.headline =
                plain_headline(s, &self.project_name, resolved_layout, &self.feature_names);
        } else {
            self.headline = "No mappable code blocks yet".to_string();
        }

        self.scene = scene;
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        let pt = point(x, y);
        // Reverse order: top-most drawn item wins.
        for hit in self.last_hits.iter().rev() {
            if hit.bounds.contains(&pt) {
                return Some(hit.target.clone());
            }
        }
        None
    }

    pub fn build_frame(
        &mut self,
        width: f32,
        height: f32,
        t: f32,
        theme: &ThemeTokens,
    ) -> SceneFrame {
        let dt = match self.last_t {
            Some(prev) if t >= prev => (t - prev).min(0.1),
            _ => 0.0,
        };
        self.last_t = Some(t);

        let colors = PartsColors::of(theme);
        let mut ops: Vec<DrawOp> = Vec::with_capacity(512);
        let mut hits: Vec<HitRegion> = Vec::with_capacity(128);
        let mut stats = SceneStats {
            layout: self.layout.as_str().to_string(),
            ..Default::default()
        };

        let Some(bridge_count) = self.scene.as_ref().map(|s| s.bridges.len()) else {
            return SceneFrame {
                width,
                height,
                bg: colors.canvas.to_css_rgba(),
                dot: colors.canvas_dot.to_css_rgba(),
                headline: self.headline.clone(),
                headline_pieces: Vec::new(),
                subtitle: self.subtitle.clone(),
                ops,
                hits,
                cursor: CursorKind::Default,
                needs_anim_frame: false,
                stats,
            };
        };

        // Step bridge & block lift springs before borrowing `self.scene`.
        let mut any_spring_active = false;
        let mut bridge_lifts = Vec::with_capacity(bridge_count);
        for bi in 0..bridge_count {
            let is_hovered =
                matches!(self.hovered, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_selected =
                matches!(self.selected, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_walk_bridge = self.walk.active && self.walk.bridge_index == Some(bi);
            let target = if is_walk_bridge || is_selected {
                4.0
            } else if is_hovered {
                if self.pressed {
                    -2.5
                } else {
                    4.0
                }
            } else {
                0.0
            };
            let spring = self
                .bridge_lift_springs
                .entry(bi)
                .or_insert_with(|| motion::Spring::new(0.0));
            let val = spring.step(target, dt, motion::SPRING_CRITICAL, self.reduce_motion);
            if !spring.is_settled(target, 0.02) {
                any_spring_active = true;
            }
            bridge_lifts.push(val);
        }

        let block_keys: Vec<BlockRef> = self.block_meta.keys().copied().collect();
        let mut block_lifts: BTreeMap<BlockRef, f32> = BTreeMap::new();
        for bref in block_keys {
            let meta = &self.block_meta[&bref];
            let is_hovered = matches!(
                self.hovered,
                Some(HitTarget::Block { ground, slab, block, .. })
                    if ground == bref.ground && slab == bref.slab && block == bref.block
            );
            let is_selected = matches!(
                self.selected,
                Some(HitTarget::Block { ground, slab, block, .. })
                    if ground == bref.ground && slab == bref.slab && block == bref.block
            );
            let is_walk_current = self.walk.active
                && self.walk.stops.get(self.walk.current).is_some_and(|st| {
                    st.file == meta.file
                        && st
                            .symbol
                            .as_deref()
                            .map(|sym| sym == meta.symbol)
                            .unwrap_or(true)
                });
            let target = if is_walk_current || is_selected {
                3.5
            } else if is_hovered {
                if self.pressed {
                    -3.5
                } else {
                    2.5
                }
            } else {
                0.0
            };
            let spring = self
                .block_lift_springs
                .entry(bref)
                .or_insert_with(|| motion::Spring::new(0.0));
            let val = spring.step(target, dt, motion::SPRING_CRITICAL, self.reduce_motion);
            if !spring.is_settled(target, 0.02) {
                any_spring_active = true;
            }
            block_lifts.insert(bref, val);
        }

        let Some(ref scene) = self.scene else {
            unreachable!();
        };

        let headline_pieces = build_headline_pieces(
            scene,
            &self.project_name,
            self.layout,
            &self.feature_names,
            &colors,
        );
        self.headline = plain_headline(scene, &self.project_name, self.layout, &self.feature_names);

        let Some(view) = FrameView::fit(scene, self.camera, width, height) else {
            return SceneFrame {
                width,
                height,
                bg: colors.canvas.to_css_rgba(),
                dot: colors.canvas_dot.to_css_rgba(),
                headline: self.headline.clone(),
                headline_pieces,
                subtitle: self.subtitle.clone(),
                ops,
                hits,
                cursor: CursorKind::Default,
                needs_anim_frame: false,
                stats,
            };
        };

        stats.grounds = scene.grounds.len();
        stats.bridges = scene.bridges.len();

        let halo = Some(colors.canvas.opacity(0.88));
        let focus_active = self.walk.active
            || !self.story_files.is_empty()
            || !self.pack_files.is_empty()
            || self.changes.active
            || self.lights.active;

        // 1. Grounds (back-to-front by center depth)
        let mut ground_order: Vec<usize> = (0..scene.grounds.len()).collect();
        ground_order.sort_by(|&a, &b| {
            let ga = &scene.grounds[a].area;
            let gb = &scene.grounds[b].area;
            let da = view.depth(ga.x + ga.width * 0.5, ga.z + ga.depth * 0.5);
            let db = view.depth(gb.x + gb.width * 0.5, gb.z + gb.depth * 0.5);
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut avoid_bounds: Vec<Bounds<f32>> = Vec::new();
        let all_block_hulls: Vec<Vec<Point<f32>>> = scene
            .grounds
            .iter()
            .flat_map(|g| &g.slabs)
            .flat_map(|s| &s.blocks)
            .map(|b| box_outline(&view, &b.area))
            .collect();
        let all_bridge_hulls: Vec<Vec<Point<f32>>> = scene
            .bridges
            .iter()
            .map(|br| box_outline(&view, &br.area))
            .collect();

        for (order_idx, &gi) in ground_order.iter().enumerate() {
            let g = &scene.grounds[gi];
            let settle = motion::ground_settle(t, order_idx, self.reduce_motion);
            let ground_lift = (1.0 - settle) * motion::GROUND_SETTLE_PX;
            let ground_alpha = (settle * 1.5).min(1.0);
            if ground_alpha <= 0.01 {
                continue;
            }
            let mut g_faces = colors.ground;
            if self.lights.active {
                if let Some(fi) = g.feature {
                    if self.lights.lit_features.contains(&fi) {
                        g_faces = brighten(g_faces, 0.16);
                    } else {
                        g_faces = faded(g_faces, 0.55);
                    }
                }
            }
            if ground_alpha < 0.99 {
                g_faces = faded(g_faces, ground_alpha);
            }
            push_box(&mut ops, &view, &g.area, g_faces, ground_lift);

            // Ground / feature label at a collision-free edge using short spoken part name
            let label_text = g
                .feature
                .and_then(|fi| self.feature_names.get(&fi).cloned())
                .unwrap_or_else(|| short_spoken_part_name(&g.name));
            let est_w = (label_text.chars().count() as f32 * 9.2).max(44.0);
            let label_pt = ground_name_at(
                &view,
                &g.area,
                est_w,
                width,
                height,
                &all_block_hulls,
                &all_bridge_hulls,
                &avoid_bounds,
            );
            let label_color = if g.feature.is_some() {
                colors.text
            } else {
                colors.part_color(g.side)
            }
            .opacity(ground_alpha);
            let label_at = point(label_pt.x, label_pt.y - ground_lift);
            ops.push(DrawOp::text(
                label_text.clone(),
                label_at,
                16.0,
                22.0,
                label_color,
                FontWeight::BOLD,
                false,
                halo,
                false,
            ));
            avoid_bounds.push(Bounds::new(label_at, size(est_w, 22.0)));
            if let Some(fi) = g.feature {
                hits.push(HitRegion {
                    target: HitTarget::Feature {
                        ground: gi,
                        feature_index: fi,
                        name: label_text.clone(),
                    },
                    bounds: Bounds::new(
                        point(label_at.x - 6.0, label_at.y - 4.0),
                        size(est_w.max(80.0), 26.0),
                    ),
                });
            }
        }

        // 2. Slabs (drawn slabs only, back-to-front; no overlapping slab filenames)
        let mut slabs: Vec<(usize, usize, f32)> = Vec::new();
        for (gi, g) in scene.grounds.iter().enumerate() {
            for (si, s) in g.slabs.iter().enumerate() {
                if s.drawn {
                    let d =
                        view.depth(s.area.x + s.area.width * 0.5, s.area.z + s.area.depth * 0.5);
                    slabs.push((gi, si, d));
                }
            }
        }
        slabs.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
        stats.slabs = slabs.len();

        for (gi, si, _) in slabs {
            let s = &scene.grounds[gi].slabs[si];
            let settle = motion::ground_settle(t, gi, self.reduce_motion);
            let slab_lift = (1.0 - settle) * motion::GROUND_SETTLE_PX;
            let slab_alpha = (settle * 1.5).min(1.0);
            if slab_alpha <= 0.01 {
                continue;
            }
            let mut s_faces = if focus_active {
                faded(colors.slab, 0.72)
            } else {
                colors.slab
            };
            if slab_alpha < 0.99 {
                s_faces = faded(s_faces, slab_alpha);
            }
            push_box(&mut ops, &view, &s.area, s_faces, slab_lift);
        }

        // 3. Bridges (back-to-front)
        let mut bridge_order: Vec<(usize, f32)> = scene
            .bridges
            .iter()
            .enumerate()
            .map(|(i, br)| {
                let d = view.depth(
                    br.area.x + br.area.width * 0.5,
                    br.area.z + br.area.depth * 0.5,
                );
                (i, d)
            })
            .collect();
        bridge_order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let mut bridge_hit_polys: Vec<(usize, Vec<Point<f32>>)> = Vec::new();

        for (bi, _) in &bridge_order {
            let bi = *bi;
            let br = &scene.bridges[bi];
            let grow = motion::bridge_grow(t, bi, self.reduce_motion);
            if grow <= 0.001 {
                continue;
            }

            let is_hovered =
                matches!(self.hovered, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_selected =
                matches!(self.selected, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_walk_bridge = self.walk.active && self.walk.bridge_index == Some(bi);

            let flash = motion::bridge_flash(t, bi, self.reduce_motion);
            let lift = bridge_lifts.get(bi).copied().unwrap_or(0.0) + flash * 3.0;

            let mut faces = colors.bridge;
            if is_walk_bridge || is_selected || is_hovered {
                faces = brighten(faces, 0.25);
            } else if flash > 0.01 {
                faces = brighten(faces, flash * 0.32);
            } else if focus_active {
                faces = faded(faces, 0.28);
            }

            let mut area = br.area;
            if grow < 0.999 {
                if area.depth >= area.width {
                    area.depth *= grow;
                } else {
                    area.width *= grow;
                }
            }

            let top_poly = push_box(&mut ops, &view, &area, faces, lift);
            bridge_hit_polys.push((bi, top_poly.clone()));

            // Traveling light pulse along bridge using motion::bridge_light
            if (!focus_active || is_walk_bridge || is_hovered || is_selected) && grow >= 0.99 {
                if let Some(light) = motion::bridge_light(t, bi, self.reduce_motion) {
                    let (lx, ly, lz) = bridge_point(br.area, light.position);
                    let lp = view.at(lx, ly + 0.5, lz);
                    ops.push(DrawOp::ellipse(
                        point(lp.x, lp.y - lift),
                        3.4,
                        2.3,
                        colors.light.opacity(light.strength * 0.95),
                    ));
                }
            }
        }

        // 4. Blocks (back-to-front by center depth)
        let mut blocks: Vec<(BlockRef, f32)> = Vec::new();
        for (gi, g) in scene.grounds.iter().enumerate() {
            for (si, s) in g.slabs.iter().enumerate() {
                for (bi, b) in s.blocks.iter().enumerate() {
                    let d =
                        view.depth(b.area.x + b.area.width * 0.5, b.area.z + b.area.depth * 0.5);
                    blocks.push((
                        BlockRef {
                            ground: gi,
                            slab: si,
                            block: bi,
                        },
                        d,
                    ));
                }
            }
        }
        blocks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        stats.blocks = blocks.len();

        let mut block_tops: Vec<(BlockRef, BlockMeta, Point<f32>, Vec<Point<f32>>)> = Vec::new();
        let mut placed_block_labels: Vec<Bounds<f32>> = Vec::new();
        let mut pending_block_labels: Vec<(String, Point<f32>, f32, FontWeight, bool)> = Vec::new();

        for (rise_idx, (bref, _)) in blocks.iter().copied().enumerate() {
            let g = &scene.grounds[bref.ground];
            let s = &g.slabs[bref.slab];
            let b = &s.blocks[bref.block];

            let rise = motion::block_rise(
                t,
                motion::block_rise_start(rise_idx.min(13)),
                self.reduce_motion,
            );
            if rise <= 0.001 {
                continue;
            }

            let meta = self.block_meta.get(&bref).cloned().unwrap_or(BlockMeta {
                file: String::new(),
                symbol: String::new(),
                line: 1,
            });

            let is_hovered = matches!(
                self.hovered,
                Some(HitTarget::Block { ground, slab, block, .. })
                    if ground == bref.ground && slab == bref.slab && block == bref.block
            );
            let is_selected = matches!(
                self.selected,
                Some(HitTarget::Block { ground, slab, block, .. })
                    if ground == bref.ground && slab == bref.slab && block == bref.block
            );

            let walk_stop_idx = if self.walk.active {
                self.walk.stops.iter().position(|st| {
                    st.file == meta.file
                        && st
                            .symbol
                            .as_deref()
                            .map(|sym| sym == meta.symbol)
                            .unwrap_or(true)
                })
            } else {
                None
            };
            let is_walk_current = walk_stop_idx == Some(self.walk.current) && self.walk.active;
            let is_story = self.story_files.contains(&meta.file);
            let is_pack = self.pack_files.contains(&meta.file);

            let mut faces = match s.side {
                GroundSide::Sends => colors.sends,
                GroundSide::Answers => colors.answers,
            };

            let mut has_focus = is_walk_current || is_story || is_pack || is_selected;
            if self.changes.active {
                if self.changes.added.contains(&meta.file) {
                    faces = faces_of(colors.success, 0.56, colors.mode);
                    has_focus = true;
                } else if self.changes.deleted.contains(&meta.file) {
                    faces = faces_of(colors.danger, 0.56, colors.mode);
                    has_focus = true;
                } else if self.changes.modified.contains(&meta.file) {
                    faces = faces_of(colors.warning, 0.58, colors.mode);
                    has_focus = true;
                } else if self.changes.callers.contains(&meta.file) {
                    faces = faces_of(colors.accent, 0.52, colors.mode);
                    has_focus = true;
                }
                if self.changes.focused_file.as_deref() == Some(meta.file.as_str()) {
                    faces = brighten(faces, 0.22);
                    has_focus = true;
                }
            }

            if self.lights.active {
                let is_lit = g
                    .feature
                    .map(|fi| self.lights.lit_features.contains(&fi))
                    .unwrap_or(false);
                if is_lit {
                    faces = brighten(faces, 0.18);
                    has_focus = true;
                } else {
                    faces = faded(faces, 0.34);
                }
            }

            if is_hovered || is_selected || is_walk_current || is_story || is_pack {
                faces = brighten(faces, 0.22);
            } else if focus_active && !has_focus && walk_stop_idx.is_none() {
                faces = faded(faces, 0.26);
            }

            let lift = block_lifts.get(&bref).copied().unwrap_or(0.0);

            if lift > 0.5 {
                let base_c = view.at(
                    b.area.x + b.area.width * 0.5,
                    b.area.y,
                    b.area.z + b.area.depth * 0.5,
                );
                ops.push(DrawOp::ellipse(
                    base_c,
                    (b.area.width * view.scale * 0.45).max(8.0),
                    (b.area.depth * view.scale * 0.28).max(5.0),
                    Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 0.0,
                        a: 0.22,
                    },
                ));
            }

            let mut rising_area = b.area;
            rising_area.height *= rise;
            let top_poly = push_box(&mut ops, &view, &rising_area, faces, lift);

            if is_selected || is_walk_current || is_story || is_pack {
                ops.push(DrawOp::ring(top_poly.clone(), 2.2, colors.accent));
            } else if self.lights.active && self.lights.dimmed_files.contains(&meta.file) {
                ops.push(DrawOp::ring(top_poly.clone(), 2.0, colors.warning));
            }

            let top_center = view.at(
                rising_area.x + rising_area.width * 0.5,
                rising_area.y + rising_area.height,
                rising_area.z + rising_area.depth * 0.5,
            );
            let front_right = view.at(
                rising_area.x + rising_area.width,
                rising_area.y,
                rising_area.z + rising_area.depth * 0.5,
            );
            let back_left = view.at(
                rising_area.x,
                rising_area.y + rising_area.height,
                rising_area.z + rising_area.depth * 0.5,
            );
            let front_bottom = view.at(
                rising_area.x + rising_area.width * 0.5,
                rising_area.y,
                rising_area.z + rising_area.depth,
            );

            // Clean, non-colliding block label positioned outside all block & bridge hulls
            if rise >= 0.85 {
                let short_file = meta.file.rsplit('/').next().unwrap_or(&meta.file);
                let raw_name = if meta.symbol.is_empty() {
                    short_file
                } else {
                    &meta.symbol
                };
                let display_name = truncate_label(raw_name, 22);
                let label_w = (display_name.chars().count() as f32 * 6.5).max(18.0);
                let label_h = 14.0;
                let force_show = is_hovered || is_selected || is_walk_current;

                let candidates = match s.side {
                    GroundSide::Sends => [
                        (
                            point(back_left.x - label_w - 8.0, back_left.y - lift - 4.0),
                            false,
                        ),
                        (
                            point(front_bottom.x - label_w - 6.0, front_bottom.y - lift + 6.0),
                            false,
                        ),
                        (
                            point(front_right.x + 8.0, front_right.y - lift - 2.0),
                            false,
                        ),
                        (
                            point(top_center.x - label_w * 0.5, top_center.y - lift - 18.0),
                            false,
                        ),
                    ],
                    GroundSide::Answers => [
                        (
                            point(front_right.x + 8.0, front_right.y - lift - 2.0),
                            false,
                        ),
                        (
                            point(front_bottom.x + 4.0, front_bottom.y - lift + 6.0),
                            false,
                        ),
                        (
                            point(back_left.x - label_w - 8.0, back_left.y - lift - 4.0),
                            false,
                        ),
                        (
                            point(top_center.x - label_w * 0.5, top_center.y - lift - 18.0),
                            false,
                        ),
                    ],
                };

                let mut chosen_pos: Option<(Point<f32>, Bounds<f32>, bool)> = None;
                for (pt, align_c) in candidates {
                    let bx = if align_c { pt.x - label_w * 0.5 } else { pt.x };
                    let cand = Bounds::new(point(bx, pt.y), size(label_w, label_h));
                    let in_viewport = cand.origin.x >= 16.0
                        && cand.origin.x + cand.size.width <= width - 16.0
                        && cand.origin.y >= 60.0
                        && cand.origin.y + cand.size.height <= height - 56.0;
                    if !in_viewport {
                        continue;
                    }
                    let overlaps_label = placed_block_labels
                        .iter()
                        .chain(avoid_bounds.iter())
                        .any(|other| overlaps(&cand, other, 4.0));
                    if overlaps_label {
                        continue;
                    }
                    let padded = Bounds::new(
                        point(cand.origin.x - 3.0, cand.origin.y - 2.0),
                        size(cand.size.width + 6.0, cand.size.height + 4.0),
                    );
                    let hits_geometry = all_block_hulls
                        .iter()
                        .chain(all_bridge_hulls.iter())
                        .any(|hull| rect_meets_outline(&padded, hull));
                    if !hits_geometry {
                        chosen_pos = Some((pt, cand, align_c));
                        break;
                    }
                }
                if chosen_pos.is_none() && force_show {
                    let pt = point(top_center.x, top_center.y - lift - 18.0);
                    let cand =
                        Bounds::new(point(pt.x - label_w * 0.5, pt.y), size(label_w, label_h));
                    chosen_pos = Some((pt, cand, true));
                }

                if let Some((pt, bounds, align_c)) = chosen_pos {
                    let name_alpha =
                        if focus_active && !has_focus && walk_stop_idx.is_none() && !is_hovered {
                            0.32
                        } else {
                            0.88
                        };
                    let weight = if is_selected || is_walk_current {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    };
                    placed_block_labels.push(bounds);
                    avoid_bounds.push(bounds);
                    pending_block_labels.push((display_name, pt, name_alpha, weight, align_c));
                }
            }

            // Walk stop numbered flag
            if let Some(stop_idx) = walk_stop_idx {
                let flag_r = 11.0;
                let flag_c = point(top_center.x, top_center.y - lift - 24.0);
                let flag_bg = if stop_idx == self.walk.current {
                    colors.accent
                } else if stop_idx < self.walk.current {
                    colors.success
                } else {
                    colors.tag_fill
                };
                ops.push(DrawOp::ellipse(flag_c, flag_r, flag_r, flag_bg));
                ops.push(DrawOp::text(
                    format!("{}", stop_idx + 1),
                    point(flag_c.x, flag_c.y - 6.0),
                    11.0,
                    12.0,
                    colors.white,
                    FontWeight::BOLD,
                    false,
                    None,
                    true,
                ));
            }

            // Hit region for block
            let hit_bounds = polygon_bounds(&top_poly);
            hits.push(HitRegion {
                target: HitTarget::Block {
                    ground: bref.ground,
                    slab: bref.slab,
                    block: bref.block,
                    file: meta.file.clone(),
                    symbol: meta.symbol.clone(),
                    line: meta.line,
                },
                bounds: hit_bounds,
            });

            block_tops.push((
                bref,
                meta,
                point(top_center.x, top_center.y - lift),
                top_poly,
            ));
        }

        // Paint non-colliding block labels
        for (display_name, pt, name_alpha, weight, align_c) in pending_block_labels {
            ops.push(DrawOp::text(
                display_name,
                pt,
                10.5,
                13.0,
                colors.text.opacity(name_alpha),
                weight,
                true,
                halo,
                align_c,
            ));
        }

        // 4b. Collision-free Bridge Pill Tags (`place_tags`)
        let mut tag_order: Vec<usize> = bridge_hit_polys.iter().map(|(bi, _)| *bi).collect();
        let is_bridge_lit = |bi: usize| -> bool {
            let is_hovered =
                matches!(self.hovered, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_selected =
                matches!(self.selected, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_walk = self.walk.active && self.walk.bridge_index == Some(bi);
            is_hovered || is_selected || is_walk
        };
        tag_order.sort_by_key(|&bi| if is_bridge_lit(bi) { 0usize } else { 1usize });

        let raw_tags: Vec<String> = scene
            .bridges
            .iter()
            .map(|br| {
                let method = br.method.as_deref().unwrap_or("REQ");
                format!("{method} {}", br.path)
            })
            .collect();

        let placed_tags = place_tags(
            scene,
            &view,
            &raw_tags,
            &avoid_bounds,
            &all_block_hulls,
            &tag_order,
            is_bridge_lit,
            |bi| bridge_lifts.get(bi).copied().unwrap_or(0.0),
            Some((width, height)),
        );

        for (bi, top_poly) in &bridge_hit_polys {
            let bi = *bi;
            let br = &scene.bridges[bi];
            let method = br.method.clone().unwrap_or_else(|| "REQ".to_string());
            let (from_file, to_file) = self.bridge_files.get(&bi).cloned().unwrap_or_default();
            let mut hit_bounds = polygon_bounds(top_poly);

            if let Some(ref place) = placed_tags[bi] {
                let is_lit = is_bridge_lit(bi);
                let is_selected =
                    matches!(self.selected, Some(HitTarget::Bridge { index, .. }) if index == bi);
                let is_walk_bridge = self.walk.active && self.walk.bridge_index == Some(bi);
                let grow = motion::bridge_grow(t, bi, self.reduce_motion);
                let tag_alpha = if grow < 0.99 {
                    grow
                } else if focus_active && !is_lit {
                    0.35
                } else {
                    1.0
                };
                if tag_alpha > 0.05 {
                    ops.push(DrawOp::rect(
                        place.bounds,
                        6.0,
                        colors.tag_fill.opacity(tag_alpha),
                        Some(if is_walk_bridge || is_selected {
                            colors.accent
                        } else {
                            colors.tag_edge.opacity(tag_alpha)
                        }),
                    ));
                    ops.push(DrawOp::text(
                        place.text.clone(),
                        point(place.bounds.center().x, place.bounds.origin.y + 3.0),
                        11.0,
                        14.0,
                        colors.bridge_word.opacity(tag_alpha),
                        FontWeight::SEMIBOLD,
                        true,
                        None,
                        true,
                    ));
                    hit_bounds = hit_bounds.union(&place.bounds);
                }
            }

            hits.push(HitRegion {
                target: HitTarget::Bridge {
                    index: bi,
                    method,
                    path: br.path.clone(),
                    from_file,
                    from_line: br.from.line,
                    to_file,
                    to_line: br.to.line,
                },
                bounds: hit_bounds,
            });
        }

        // 4c. Leader-line callout annotations on default Map view
        if !focus_active && self.tab == TabFocus::Map && !scene.bridges.is_empty() {
            draw_callouts(
                &mut ops,
                scene,
                &view,
                &block_tops,
                &placed_tags,
                &bridge_lifts,
                &all_block_hulls,
                &all_bridge_hulls,
                &avoid_bounds,
                width,
                height,
                t,
                self.reduce_motion,
                &colors,
            );
        }

        // 5. Quiz A/B/C/D clickable badges directly on 3D blocks
        for badge in &self.quiz_badges {
            if let Some((_, _, top_pt, _)) = block_tops.iter().find(|(_, m, _, _)| {
                m.file == badge.file
                    && badge
                        .symbol
                        .as_deref()
                        .map(|s| s == m.symbol)
                        .unwrap_or(true)
            }) {
                let bx = top_pt.x - 15.0;
                let by = top_pt.y - 42.0;
                let bounds = Bounds::new(point(bx, by), size(30.0, 26.0));
                let fill = match badge.state {
                    QuizBadgeState::Idle => colors.tag_fill,
                    QuizBadgeState::Selected => colors.accent,
                    QuizBadgeState::Correct => colors.success,
                    QuizBadgeState::Wrong => colors.danger,
                };
                let fg = match badge.state {
                    QuizBadgeState::Idle => colors.text,
                    _ => colors.white,
                };
                ops.push(DrawOp::rect(bounds, 8.0, fill, Some(colors.accent)));
                ops.push(DrawOp::text(
                    badge.letter.clone(),
                    point(bounds.center().x, bounds.origin.y + 5.0),
                    13.0,
                    16.0,
                    fg,
                    FontWeight::BOLD,
                    false,
                    None,
                    true,
                ));
                hits.push(HitRegion {
                    target: HitTarget::QuizChoice {
                        choice_index: badge.index,
                        label: badge.letter.clone(),
                    },
                    bounds,
                });
            }
        }

        // 6. Live agent trail badges
        for badge in &self.agent_badges {
            if let Some((_, _, top_pt, _)) =
                block_tops.iter().find(|(_, m, _, _)| m.file == badge.file)
            {
                let label = format!("{} · {}", badge.agent, badge.action);
                let bw = (label.len() as f32 * 6.5 + 16.0).clamp(64.0, 180.0);
                let bounds =
                    Bounds::new(point(top_pt.x - bw * 0.5, top_pt.y - 40.0), size(bw, 20.0));
                ops.push(DrawOp::rect(bounds, 10.0, colors.accent, None));
                ops.push(DrawOp::text(
                    label,
                    point(bounds.center().x, bounds.origin.y + 3.5),
                    10.5,
                    13.0,
                    colors.white,
                    FontWeight::BOLD,
                    false,
                    None,
                    true,
                ));
            }
        }

        // 7. Screenshots standing on vertical posts above their blocks
        for screen in &self.screens {
            if let Some((_, _, top_pt, _)) = block_tops.iter().find(|(_, m, _, _)| {
                m.file == screen.file && (screen.symbol.is_empty() || m.symbol == screen.symbol)
            }) {
                let post_top = point(top_pt.x, top_pt.y - 34.0);
                ops.push(DrawOp::line(*top_pt, post_top, 1.5, colors.note_line));
                let card_w = 108.0;
                let card_h = 68.0;
                let bounds = Bounds::new(
                    point(post_top.x - card_w * 0.5, post_top.y - card_h),
                    size(card_w, card_h),
                );
                let border = if screen.stale {
                    colors.warning
                } else {
                    colors.tag_edge
                };
                ops.push(DrawOp::rect(bounds, 6.0, colors.tag_fill, Some(border)));
                ops.push(DrawOp::Image {
                    bounds: Bounds::new(
                        point(bounds.origin.x + 2.0, bounds.origin.y + 2.0),
                        size(card_w - 4.0, card_h - 4.0),
                    ),
                    radius: 4.0,
                    alpha: 1.0,
                    url: screen.url.clone(),
                });
                hits.push(HitRegion {
                    target: HitTarget::Screen {
                        screen_id: screen.id,
                        file: screen.file.clone(),
                        symbol: screen.symbol.clone(),
                    },
                    bounds,
                });
            }
        }

        let cursor = if self.dragging {
            CursorKind::Grabbing
        } else if self.hovered.is_some() {
            CursorKind::Pointer
        } else {
            CursorKind::Grab
        };

        self.last_hits = hits.clone();

        let needs_anim_frame = !self.reduce_motion
            && (!scene.bridges.is_empty()
                || motion::build_still_moving(t, false)
                || any_spring_active);

        SceneFrame {
            width,
            height,
            bg: colors.canvas.to_css_rgba(),
            dot: colors.canvas_dot.to_css_rgba(),
            headline: self.headline.clone(),
            headline_pieces,
            subtitle: self.subtitle.clone(),
            ops,
            hits,
            cursor,
            needs_anim_frame,
            stats,
        }
    }
}

fn fallback_scene(
    index: &GraphIndex,
    requests: &Requests,
    commands: Option<&Commands>,
) -> (LayoutKind, Option<PartsScene>) {
    if let Ok(s) = build_parts(index, requests) {
        return (LayoutKind::Exact, Some(s));
    }
    if let Some(cmds) = commands {
        if !cmds.commands.is_empty() {
            if let Ok(s) = build_commands_scene(index, cmds) {
                return (LayoutKind::Commands, Some(s));
            }
        }
    }
    (LayoutKind::Exact, layout_general(index))
}

fn push_box(
    ops: &mut Vec<DrawOp>,
    view: &FrameView,
    area: &Box3,
    faces: crate::canvas::colors::Faces,
    lift_px: f32,
) -> Vec<Point<f32>> {
    let (top, left, right) = view.box_faces(area, lift_px);
    ops.push(DrawOp::polygon(left, faces.left, Some(faces.edge)));
    ops.push(DrawOp::polygon(right, faces.right, Some(faces.edge)));
    ops.push(DrawOp::polygon(top.clone(), faces.top, Some(faces.edge)));
    top
}

fn polygon_bounds(pts: &[Point<f32>]) -> Bounds<f32> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    if !min_x.is_finite() {
        return Bounds::default();
    }
    Bounds::from_corners(point(min_x, min_y), point(max_x, max_y))
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Strips trailing `(subfolder)` qualifiers and lowercases known part kinds.
pub fn short_spoken_part_name(name: &str) -> String {
    let base = match name.find(" (") {
        Some(idx) if name.ends_with(')') => &name[..idx],
        _ => name,
    };
    und_core::parts::spoken_part_name(base.trim())
}

fn article(word: &str) -> &'static str {
    let first = word.chars().next().unwrap_or('a').to_ascii_lowercase();
    if matches!(first, 'a' | 'e' | 'i' | 'o' | 'u') {
        "an"
    } else {
        "a"
    }
}

fn headline_rest(
    scene: &PartsScene,
    layout: LayoutKind,
    feature_names: &BTreeMap<usize, String>,
) -> String {
    if !feature_names.is_empty()
        && matches!(
            layout,
            LayoutKind::Strips | LayoutKind::Islands | LayoutKind::Building
        )
    {
        return format!(" has {} features", feature_names.len());
    }

    let sends = scene
        .grounds
        .iter()
        .find(|g| g.side == GroundSide::Sends)
        .map(|g| short_spoken_part_name(&g.name));

    let mut answering_counts: Vec<(String, usize)> = Vec::new();
    for g in scene
        .grounds
        .iter()
        .filter(|g| g.side == GroundSide::Answers)
    {
        let k = short_spoken_part_name(&g.name);
        if let Some((_, cnt)) = answering_counts.iter_mut().find(|(n, _)| *n == k) {
            *cnt += 1;
        } else {
            answering_counts.push((k, 1));
        }
    }

    if !scene.bridges.is_empty() {
        if let (Some(sends_name), false) = (sends, answering_counts.is_empty()) {
            let one = answering_counts.len() == 1 && answering_counts[0].1 == 1;
            let said: Vec<String> = answering_counts
                .iter()
                .map(|(name, count)| {
                    if *count == 1 {
                        name.clone()
                    } else {
                        format!("{count} {name}s")
                    }
                })
                .collect();
            let to = if one {
                format!("its own {}", said[0])
            } else {
                format!("its {}", said.join(" and its "))
            };
            return format!(
                " is {} {sends_name} that talks to {to}",
                article(&sends_name)
            );
        }
    }

    let count = scene.grounds.len();
    if count <= 1 {
        " is organized around its main files".to_string()
    } else if !scene.bridges.is_empty() {
        format!(" has {count} connected parts")
    } else {
        format!(" has {count} main parts")
    }
}

fn plain_headline(
    scene: &PartsScene,
    project_name: &str,
    layout: LayoutKind,
    feature_names: &BTreeMap<usize, String>,
) -> String {
    let proj = if project_name.trim().is_empty() {
        "This project"
    } else {
        project_name.trim()
    };
    format!("{proj}{}", headline_rest(scene, layout, feature_names))
}

fn build_headline_pieces(
    scene: &PartsScene,
    project_name: &str,
    layout: LayoutKind,
    feature_names: &BTreeMap<usize, String>,
    colors: &PartsColors,
) -> Vec<HeadlinePiece> {
    let proj = if project_name.trim().is_empty() {
        "This project"
    } else {
        project_name.trim()
    };
    vec![
        HeadlinePiece {
            text: proj.to_string(),
            color: colors.accent.to_css_rgba(),
            bold: true,
        },
        HeadlinePiece {
            text: headline_rest(scene, layout, feature_names),
            color: colors.text.to_css_rgba(),
            bold: true,
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn ground_name_at(
    view: &FrameView,
    a: &Box3,
    est_w: f32,
    viewport_w: f32,
    viewport_h: f32,
    block_hulls: &[Vec<Point<f32>>],
    bridge_hulls: &[Vec<Point<f32>>],
    avoid: &[Bounds<f32>],
) -> Point<f32> {
    let corners = [
        view.at(a.x, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z + a.depth),
        view.at(a.x, a.y, a.z + a.depth),
    ];
    let leftmost = (0..4)
        .min_by(|&p, &q| corners[p].x.total_cmp(&corners[q].x))
        .unwrap_or(0);
    let next = [(leftmost + 1) % 4, (leftmost + 3) % 4]
        .into_iter()
        .max_by(|&p, &q| corners[p].y.total_cmp(&corners[q].y))
        .unwrap_or(0);
    let base = point(
        (corners[leftmost].x + corners[next].x) * 0.5 - 12.0,
        (corners[leftmost].y + corners[next].y) * 0.5 + 14.0,
    );
    let bottommost = corners
        .iter()
        .max_by(|p, q| p.y.total_cmp(&q.y))
        .copied()
        .unwrap_or(base);
    let topmost = corners
        .iter()
        .min_by(|p, q| p.y.total_cmp(&q.y))
        .copied()
        .unwrap_or(base);

    let candidates = [
        base,
        point(base.x - 24.0, base.y + 18.0),
        point(bottommost.x - est_w * 0.5, bottommost.y + 14.0),
        point(corners[leftmost].x - est_w - 10.0, corners[leftmost].y),
        point(topmost.x - est_w * 0.5, topmost.y - 26.0),
    ];
    for pt in candidates {
        let cand = Bounds::new(pt, size(est_w, 22.0));
        let in_vp = cand.origin.x >= 16.0
            && cand.origin.x + cand.size.width <= viewport_w - 16.0
            && cand.origin.y >= 60.0
            && cand.origin.y + cand.size.height <= viewport_h - 56.0;
        if !in_vp {
            continue;
        }
        let hits_geom = block_hulls
            .iter()
            .chain(bridge_hulls.iter())
            .any(|h| rect_meets_outline(&cand, h));
        let hits_avoid = avoid.iter().any(|o| overlaps(&cand, o, 4.0));
        if !hits_geom && !hits_avoid {
            return pt;
        }
    }
    point(
        base.x.clamp(20.0, (viewport_w - est_w - 20.0).max(20.0)),
        base.y.clamp(64.0, (viewport_h - 76.0).max(64.0)),
    )
}

#[derive(Clone, Debug)]
struct TagPlace {
    bounds: Bounds<f32>,
    text: String,
}

const TAG_HEIGHT: f32 = 19.0;
const TAG_GAP: f32 = 8.0;
const TAG_NAME_GAP: f32 = 6.0;
const TAG_BLOCK_CLEAR: f32 = 2.5;
const TAG_RISE: f32 = 26.0;

fn overlaps(a: &Bounds<f32>, b: &Bounds<f32>, pad: f32) -> bool {
    a.origin.x < b.origin.x + b.size.width + pad
        && b.origin.x < a.origin.x + a.size.width + pad
        && a.origin.y < b.origin.y + b.size.height + pad
        && b.origin.y < a.origin.y + a.size.height + pad
}

fn box_outline(view: &FrameView, a: &Box3) -> Vec<Point<f32>> {
    let mut points: Vec<Point<f32>> = Vec::with_capacity(8);
    for x in [a.x, a.x + a.width] {
        for y in [a.y, a.y + a.height] {
            for z in [a.z, a.z + a.depth] {
                points.push(view.at(x, y, z));
            }
        }
    }
    points.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    let cross = |o: Point<f32>, a: Point<f32>, b: Point<f32>| {
        (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
    };
    let mut hull: Vec<Point<f32>> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let list: Vec<Point<f32>> = if pass == 0 {
            points.clone()
        } else {
            points.iter().rev().copied().collect()
        };
        for p in list {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

fn rect_meets_outline(r: &Bounds<f32>, outline: &[Point<f32>]) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let corners = [
        r.origin,
        point(r.origin.x + r.size.width, r.origin.y),
        point(r.origin.x + r.size.width, r.origin.y + r.size.height),
        point(r.origin.x, r.origin.y + r.size.height),
    ];
    let mut axes: Vec<Point<f32>> = vec![point(1.0, 0.0), point(0.0, 1.0)];
    for (k, p) in outline.iter().enumerate() {
        let q = outline[(k + 1) % outline.len()];
        axes.push(point(q.y - p.y, p.x - q.x));
    }
    for axis in axes {
        let span = |list: &[Point<f32>]| {
            list.iter()
                .map(|p| p.x * axis.x + p.y * axis.y)
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let (a0, a1) = span(&corners);
        let (b0, b1) = span(outline);
        if a1 <= b0 + 0.01 || b1 <= a0 + 0.01 {
            return false;
        }
    }
    true
}

fn bridge_point(a: Box3, share: f32) -> (f32, f32, f32) {
    if a.depth >= a.width {
        (a.x + a.width * 0.5, a.y + a.height, a.z + a.depth * share)
    } else {
        (a.x + a.width * share, a.y + a.height, a.z + a.depth * 0.5)
    }
}

fn gap_share(scene: &PartsScene, bridge: Box3) -> f32 {
    let free: Vec<f32> = (0..=40)
        .map(|k| k as f32 / 40.0)
        .filter(|&share| {
            let (x, _, z) = bridge_point(bridge, share);
            !scene.grounds.iter().any(|ground| {
                let a = ground.area;
                x >= a.x && x <= a.x + a.width && z >= a.z && z <= a.z + a.depth
            })
        })
        .collect();
    match (free.first(), free.last()) {
        (Some(first), Some(last)) => (first + last) * 0.5,
        _ => 0.5,
    }
}

fn tag_shares(scene: &PartsScene, bridge: Box3) -> Vec<f32> {
    let gap = gap_share(scene, bridge);
    let mut shares: Vec<f32> = (2..=38).map(|k| k as f32 / 40.0).collect();
    shares.sort_by(|a, b| (a - gap).abs().total_cmp(&(b - gap).abs()));
    shares.insert(0, gap);
    shares
}

fn tag_candidates(tag: &str) -> Vec<String> {
    let mut out = vec![tag.to_string()];
    let (head, path) = match tag.split_once(' ') {
        Some((method, rest)) => (format!("{method} "), rest),
        None => (String::new(), tag),
    };
    let chars: Vec<char> = path.chars().collect();
    const MIN_PATH: usize = 6;
    const MIN_SAVED: usize = 3;
    if chars.len() < MIN_PATH + MIN_SAVED + 1 {
        return out;
    }
    let full_len = tag.chars().count();
    let mut push_cut = |cut: usize| {
        let prefix: String = chars[..cut].iter().collect();
        let trimmed = prefix.trim_end_matches(['/', '-', '_', '.']);
        if trimmed.chars().count() < MIN_PATH {
            return;
        }
        let candidate = format!("{head}{trimmed}…");
        if candidate.chars().count() + MIN_SAVED <= full_len && !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    let mut boundaries: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter(|&(i, ch)| matches!(ch, '/' | '-' | '_' | '.') && i >= MIN_PATH)
        .map(|(i, _)| i)
        .collect();
    boundaries.reverse();
    for cut in boundaries {
        push_cut(cut);
    }
    let mut len = chars.len().saturating_sub(MIN_SAVED + 1);
    while len >= MIN_PATH {
        push_cut(len);
        len = len.saturating_sub(3);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn place_tags(
    scene: &PartsScene,
    view: &FrameView,
    raw_tags: &[String],
    avoid: &[Bounds<f32>],
    block_hulls: &[Vec<Point<f32>>],
    order: &[usize],
    lit: impl Fn(usize) -> bool,
    lift_of: impl Fn(usize) -> f32,
    viewport: Option<(f32, f32)>,
) -> Vec<Option<TagPlace>> {
    let mut placed: Vec<Option<TagPlace>> = vec![None; scene.bridges.len()];
    let mut kept: Vec<Bounds<f32>> = Vec::new();
    let measure_w = |text: &str| (text.chars().count() as f32 * 6.8).max(32.0) + 18.0;

    for &b in order {
        let bridge = &scene.bridges[b];
        let is_lit = lit(b);
        let lift = lift_of(b);
        let shares = tag_shares(scene, bridge.area);
        let texts = if is_lit {
            vec![raw_tags[b].clone()]
        } else {
            tag_candidates(&raw_tags[b])
        };

        let bounds_for = |width: f32, share: f32, by: Point<f32>| {
            let (x, y, z) = bridge_point(bridge.area, share);
            let middle = view.at(x, y, z);
            Bounds::new(
                point(
                    middle.x - width * 0.5 + by.x,
                    middle.y - lift - TAG_RISE + by.y,
                ),
                size(width, TAG_HEIGHT),
            )
        };
        let free_of_tags =
            |mine: &Bounds<f32>| !kept.iter().any(|other| overlaps(mine, other, TAG_GAP));
        let free_of_names = |mine: &Bounds<f32>| {
            !avoid
                .iter()
                .any(|other| overlaps(mine, other, TAG_NAME_GAP))
        };
        let off_blocks = |mine: &Bounds<f32>| {
            let padded = Bounds::new(
                point(
                    mine.origin.x - TAG_BLOCK_CLEAR,
                    mine.origin.y - TAG_BLOCK_CLEAR,
                ),
                size(
                    mine.size.width + 2.0 * TAG_BLOCK_CLEAR,
                    mine.size.height + 2.0 * TAG_BLOCK_CLEAR,
                ),
            );
            !block_hulls
                .iter()
                .any(|hull| rect_meets_outline(&padded, hull))
        };
        let in_viewport = |mine: &Bounds<f32>| match viewport {
            Some((vw, vh)) => {
                mine.origin.x >= 16.0
                    && mine.origin.x + mine.size.width <= vw - 16.0
                    && mine.origin.y >= 64.0
                    && mine.origin.y + mine.size.height <= vh - 56.0
            }
            None => true,
        };
        let offsets = [point(0.0, 0.0), point(0.0, 8.0), point(0.0, 16.0)];

        let mut chosen: Option<TagPlace> = None;
        for text in &texts {
            let width = measure_w(text);
            'search: for by in &offsets {
                for &share in &shares {
                    let mine = bounds_for(width, share, *by);
                    if in_viewport(&mine)
                        && free_of_tags(&mine)
                        && free_of_names(&mine)
                        && off_blocks(&mine)
                    {
                        chosen = Some(TagPlace {
                            bounds: mine,
                            text: text.clone(),
                        });
                        break 'search;
                    }
                }
            }
            if chosen.is_some() {
                break;
            }
        }

        // Lit (hovered / selected / walked) bridges always show their full tag
        if chosen.is_none() && is_lit {
            let text = &raw_tags[b];
            let width = measure_w(text);
            let best = shares
                .iter()
                .map(|&share| bounds_for(width, share, point(0.0, 0.0)))
                .min_by(|a, b| {
                    let score = |mine: &Bounds<f32>| {
                        if free_of_names(mine) && off_blocks(mine) {
                            0u8
                        } else if free_of_names(mine) {
                            1
                        } else {
                            2
                        }
                    };
                    score(a).cmp(&score(b))
                })
                .unwrap_or_else(|| {
                    bounds_for(width, gap_share(scene, bridge.area), point(0.0, 0.0))
                });
            chosen = Some(TagPlace {
                bounds: best,
                text: text.clone(),
            });
        }

        if let Some(place) = chosen {
            kept.push(place.bounds);
            placed[b] = Some(place);
        }
    }
    placed
}

fn callout_box_is_free(
    box_bounds: &Bounds<f32>,
    viewport_w: f32,
    viewport_h: f32,
    block_hulls: &[Vec<Point<f32>>],
    bridge_hulls: &[Vec<Point<f32>>],
    placed_tags: &[Option<TagPlace>],
    avoid: &[Bounds<f32>],
) -> bool {
    if box_bounds.origin.x < 16.0
        || box_bounds.origin.x + box_bounds.size.width > viewport_w - 16.0
        || box_bounds.origin.y < 64.0
        || box_bounds.origin.y + box_bounds.size.height > viewport_h - 60.0
    {
        return false;
    }
    let hits_geom = block_hulls
        .iter()
        .chain(bridge_hulls.iter())
        .any(|h| rect_meets_outline(box_bounds, h));
    if hits_geom {
        return false;
    }
    let hits_tags = placed_tags
        .iter()
        .flatten()
        .any(|t| overlaps(box_bounds, &t.bounds, 6.0));
    if hits_tags {
        return false;
    }
    !avoid.iter().any(|a| overlaps(box_bounds, a, 6.0))
}

#[allow(clippy::too_many_arguments)]
fn draw_callouts(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    block_tops: &[(BlockRef, BlockMeta, Point<f32>, Vec<Point<f32>>)],
    placed_tags: &[Option<TagPlace>],
    bridge_lifts: &[f32],
    block_hulls: &[Vec<Point<f32>>],
    bridge_hulls: &[Vec<Point<f32>>],
    avoid: &[Bounds<f32>],
    width: f32,
    height: f32,
    t: f32,
    reduce_motion: bool,
    colors: &PartsColors,
) {
    let note = motion::note_arrival(t, reduce_motion);
    if note.dot <= 0.01 {
        return;
    }

    let mut used_callout_boxes: Vec<Bounds<f32>> = Vec::new();

    // 1. Start callout: entry block on the sends ground
    let sends_ground_idx = scene
        .grounds
        .iter()
        .position(|g| g.side == GroundSide::Sends)
        .unwrap_or(0);
    if let Some((_, meta, top_pt, _)) = block_tops
        .iter()
        .find(|(bref, _, _, _)| bref.ground == sends_ground_idx)
        .or_else(|| block_tops.first())
    {
        let dot = *top_pt;
        let spot = format!("line {} of {}", meta.line, meta.file);
        let text_w = (spot.chars().count() as f32 * 7.0).max(110.0);
        let text_h = 38.0;

        let offsets = [
            point(-110.0, -44.0),
            point(-130.0, -64.0),
            point(0.0, -76.0),
            point(120.0, -48.0),
            point(-140.0, 28.0),
        ];
        let mut chosen_end: Option<Point<f32>> = None;
        for off in offsets {
            let end = point(dot.x + off.x, dot.y + off.y);
            let box_b = Bounds::new(
                point(end.x - text_w * 0.5 - 8.0, end.y - 22.0),
                size(text_w + 16.0, text_h),
            );
            if callout_box_is_free(
                &box_b,
                width,
                height,
                block_hulls,
                bridge_hulls,
                placed_tags,
                avoid,
            ) {
                used_callout_boxes.push(box_b);
                chosen_end = Some(end);
                break;
            }
        }

        if let Some(end) = chosen_end {
            let cur_end = point(
                dot.x + (end.x - dot.x) * note.line,
                dot.y + (end.y - dot.y) * note.line,
            );
            if note.line > 0.01 {
                ops.push(DrawOp::line(dot, cur_end, 1.3, colors.note_line));
            }
            ops.push(DrawOp::ellipse(
                dot,
                3.2 * note.dot,
                3.2 * note.dot,
                colors.white.opacity(note.dot),
            ));
            if note.words.opacity > 0.01 {
                let text_y = end.y - 18.0 + note.words.rise_px;
                ops.push(DrawOp::text(
                    "it starts here",
                    point(end.x - 8.0, text_y),
                    13.0,
                    16.0,
                    colors.text.opacity(note.words.opacity),
                    FontWeight::NORMAL,
                    false,
                    None,
                    true,
                ));
                ops.push(DrawOp::text(
                    spot,
                    point(end.x - 8.0, text_y + 18.0),
                    11.5,
                    15.0,
                    colors.accent.opacity(note.words.opacity),
                    FontWeight::NORMAL,
                    true,
                    None,
                    true,
                ));
            }
        }
    }

    // 2. Bridge callout: pick a placed tag (prefer upper/outermost placed tag so it points into open space)
    let placed_indices: Vec<usize> = placed_tags
        .iter()
        .enumerate()
        .filter_map(|(i, t)| t.as_ref().map(|_| i))
        .collect();
    let candidate_bridges = if placed_indices.is_empty() {
        vec![0usize]
    } else {
        placed_indices.into_iter().rev().collect()
    };

    let sends_name = scene
        .grounds
        .iter()
        .find(|g| g.side == GroundSide::Sends)
        .map(|g| short_spoken_part_name(&g.name))
        .unwrap_or_else(|| "web app".to_string());
    let server_name = scene
        .grounds
        .iter()
        .find(|g| g.side == GroundSide::Answers)
        .map(|g| short_spoken_part_name(&g.name))
        .unwrap_or_else(|| "server".to_string());

    let box_w = 270.0;
    let box_h = 40.0;
    let offsets = [
        point(105.0, -93.0),
        point(120.0, -60.0),
        point(-280.0, -90.0),
        point(-280.0, 60.0),
        point(105.0, 75.0),
        point(0.0, -110.0),
    ];

    let mut bridge_choice: Option<(Point<f32>, Point<f32>)> = None;
    'outer: for feat_idx in candidate_bridges {
        let Some(br) = scene.bridges.get(feat_idx) else {
            continue;
        };
        let lift = bridge_lifts.get(feat_idx).copied().unwrap_or(0.0);
        let dot = if let Some(Some(place)) = placed_tags.get(feat_idx) {
            point(
                place.bounds.origin.x + place.bounds.size.width,
                place.bounds.origin.y + place.bounds.size.height * 0.5,
            )
        } else {
            let (x, y, z) = bridge_point(br.area, gap_share(scene, br.area));
            let p = view.at(x, y, z);
            point(p.x, p.y - lift)
        };
        for off in offsets {
            let end = point(dot.x + off.x, dot.y + off.y);
            let box_x = if off.x < 0.0 {
                end.x - box_w - 8.0
            } else {
                end.x + 8.0
            };
            let box_b = Bounds::new(point(box_x, end.y - 18.0), size(box_w, box_h));
            let hits_used = used_callout_boxes.iter().any(|u| overlaps(&box_b, u, 8.0));
            if !hits_used
                && callout_box_is_free(
                    &box_b,
                    width,
                    height,
                    block_hulls,
                    bridge_hulls,
                    placed_tags,
                    avoid,
                )
            {
                bridge_choice = Some((dot, point(box_x, end.y)));
                break 'outer;
            }
        }
    }

    if let Some((dot, text_anchor)) = bridge_choice {
        let line_end = point(
            if text_anchor.x < dot.x {
                text_anchor.x + box_w
            } else {
                text_anchor.x - 8.0
            },
            text_anchor.y,
        );
        let cur_end = point(
            dot.x + (line_end.x - dot.x) * note.line,
            dot.y + (line_end.y - dot.y) * note.line,
        );
        if note.line > 0.01 {
            ops.push(DrawOp::line(dot, cur_end, 1.3, colors.note_line));
        }
        ops.push(DrawOp::ellipse(
            dot,
            3.2 * note.dot,
            3.2 * note.dot,
            colors.white.opacity(note.dot),
        ));
        if note.words.opacity > 0.01 {
            let alpha = note.words.opacity;
            let row1_parts = [
                ("each ", colors.text.opacity(alpha), false),
                ("bridge", colors.bridge_word.opacity(alpha), true),
                (
                    " is one request from the ",
                    colors.text.opacity(alpha),
                    false,
                ),
                (sends_name.as_str(), colors.web_app.opacity(alpha), true),
                (" to", colors.text.opacity(alpha), false),
            ];
            let row1_text: String = row1_parts.iter().map(|(s, _, _)| *s).collect();
            let row1_runs: Vec<(usize, String)> = row1_parts
                .iter()
                .map(|(s, c, _)| (s.len(), c.to_css_rgba()))
                .collect();
            let row1_bold: Vec<bool> = row1_parts.iter().map(|(_, _, b)| *b).collect();

            let text_y = text_anchor.y - 16.0 + note.words.rise_px;
            ops.push(DrawOp::StyledLine {
                text: row1_text,
                runs: row1_runs,
                bold_runs: row1_bold,
                at: point(text_anchor.x, text_y),
                size: 13.0,
                line_height: 16.0,
                weight: FontWeight::NORMAL.0,
                mono: false,
                align_center: false,
            });

            let row2_parts = [
                ("the ", colors.text.opacity(alpha), false),
                (server_name.as_str(), colors.server.opacity(alpha), true),
            ];
            let row2_text: String = row2_parts.iter().map(|(s, _, _)| *s).collect();
            let row2_runs: Vec<(usize, String)> = row2_parts
                .iter()
                .map(|(s, c, _)| (s.len(), c.to_css_rgba()))
                .collect();
            let row2_bold: Vec<bool> = row2_parts.iter().map(|(_, _, b)| *b).collect();

            ops.push(DrawOp::StyledLine {
                text: row2_text,
                runs: row2_runs,
                bold_runs: row2_bold,
                at: point(text_anchor.x, text_y + 18.0),
                size: 13.0,
                line_height: 16.0,
                weight: FontWeight::NORMAL.0,
                mono: false,
                align_center: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::model::{Edge, EdgeKind, Graph, Node, NodeKind};

    fn sample_index() -> GraphIndex {
        let mut graph = Graph::default();
        graph.nodes.push(Node {
            id: "file:web/src/app.ts".into(),
            kind: NodeKind::File,
            subkind: None,
            name: "app.ts".into(),
            path: Some("web/src/app.ts".into()),
            parent: None,
            start_line: Some(1),
            end_line: Some(40),
            exported: true,
            signature: None,
            doc: None,
            summary: None,
            body_hash: None,
            loc: Some(40),
        });
        graph.nodes.push(Node {
            id: "fn:web/src/app.ts:loadItems".into(),
            kind: NodeKind::Function,
            subkind: None,
            name: "loadItems".into(),
            path: Some("web/src/app.ts".into()),
            parent: Some("file:web/src/app.ts".into()),
            start_line: Some(5),
            end_line: Some(25),
            exported: true,
            signature: None,
            doc: None,
            summary: None,
            body_hash: None,
            loc: Some(20),
        });
        graph.edges.push(Edge {
            src: "file:web/src/app.ts".into(),
            dst: "fn:web/src/app.ts:loadItems".into(),
            kind: EdgeKind::Contains,
            confidence: und_core::model::Confidence::Exact,
            line: Some(5),
        });
        GraphIndex::new(graph)
    }

    #[test]
    fn builds_headless_frame_and_serializes_to_json() {
        let index = sample_index();
        let reqs = Requests::default();
        let mut engine = SceneEngine::build(&index, &reqs, None, None, LayoutKind::Exact);
        let theme = ThemeTokens::static_noir();
        let frame = engine.build_frame(1200.0, 800.0, 1.0, &theme);
        assert!(!frame.ops.is_empty());
        let json = serde_json::to_string(&frame).unwrap();
        assert!(json.contains("\"op\":\"polygon\""));
    }

    fn fullstack_parts_scene(bridge_count: usize) -> PartsScene {
        use und_core::layout_parts::{
            BlockRole, BlockSize, PartsBlock, PartsBridge, PartsGround, PartsSlab, SlabRef,
        };
        use und_core::parts::PartKind;
        use und_core::requests::CodePlace;

        let mut bridges = Vec::new();
        for i in 0..bridge_count {
            let z = 10.0 + (i as f32) * 14.0;
            bridges.push(PartsBridge {
                area: Box3 {
                    x: 80.0,
                    y: 4.0,
                    z,
                    width: 60.0,
                    height: 3.0,
                    depth: 6.0,
                },
                method: Some("POST".to_string()),
                path: format!("/api/v1/resource_{i}"),
                from: CodePlace {
                    part: 0,
                    file: 0,
                    function: None,
                    line: 10 + i as u32,
                },
                to: CodePlace {
                    part: 1,
                    file: 1,
                    function: None,
                    line: 20 + i as u32,
                },
                from_slab: SlabRef { ground: 0, slab: 0 },
                from_block: Some(BlockRef {
                    ground: 0,
                    slab: 0,
                    block: 0,
                }),
                to_block: BlockRef {
                    ground: 1,
                    slab: 0,
                    block: 0,
                },
            });
        }

        PartsScene {
            grounds: vec![
                PartsGround {
                    part: 0,
                    kind: PartKind::WebApp,
                    name: "Web app (client)".to_string(),
                    side: GroundSide::Sends,
                    area: Box3 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        width: 90.0,
                        height: 4.0,
                        depth: (bridge_count as f32) * 14.0 + 30.0,
                    },
                    slabs: vec![PartsSlab {
                        file: 0,
                        row: 0,
                        side: GroundSide::Sends,
                        left_out_functions: 0,
                        area: Box3 {
                            x: 10.0,
                            y: 4.0,
                            z: 10.0,
                            width: 60.0,
                            height: 2.0,
                            depth: 40.0,
                        },
                        blocks: vec![PartsBlock {
                            node: 0,
                            role: BlockRole::Sends,
                            lines: 40,
                            size: BlockSize::Medium,
                            starts: true,
                            requests: bridge_count,
                            marks: Vec::new(),
                            area: Box3 {
                                x: 14.0,
                                y: 6.0,
                                z: 14.0,
                                width: 16.0,
                                height: 14.0,
                                depth: 16.0,
                            },
                        }],
                        drawn: true,
                    }],
                    quiet_files: 0,
                    left_out_functions: 0,
                    feature: None,
                },
                PartsGround {
                    part: 1,
                    kind: PartKind::Server,
                    name: "Server".to_string(),
                    side: GroundSide::Answers,
                    area: Box3 {
                        x: 130.0,
                        y: 0.0,
                        z: 0.0,
                        width: 90.0,
                        height: 4.0,
                        depth: (bridge_count as f32) * 14.0 + 30.0,
                    },
                    slabs: vec![PartsSlab {
                        file: 1,
                        row: 0,
                        side: GroundSide::Answers,
                        left_out_functions: 0,
                        area: Box3 {
                            x: 140.0,
                            y: 4.0,
                            z: 10.0,
                            width: 60.0,
                            height: 2.0,
                            depth: 40.0,
                        },
                        blocks: vec![PartsBlock {
                            node: 1,
                            role: BlockRole::Handles,
                            lines: 40,
                            size: BlockSize::Medium,
                            starts: false,
                            requests: bridge_count,
                            marks: Vec::new(),
                            area: Box3 {
                                x: 144.0,
                                y: 6.0,
                                z: 14.0,
                                width: 16.0,
                                height: 14.0,
                                depth: 16.0,
                            },
                        }],
                        drawn: true,
                    }],
                    quiet_files: 0,
                    left_out_functions: 0,
                    feature: None,
                },
            ],
            bridges,
            left_out_bridges: 0,
            other_requests: 0,
            left_out_features: 0,
        }
    }

    #[test]
    fn place_tags_produces_zero_overlapping_bridge_pills() {
        let scene = fullstack_parts_scene(12);
        let view = FrameView::fit(&scene, FIRST_CAMERA, 1280.0, 800.0).unwrap();
        let raw_tags: Vec<String> = scene
            .bridges
            .iter()
            .map(|br| format!("{} {}", br.method.as_deref().unwrap_or("REQ"), br.path))
            .collect();
        let order: Vec<usize> = (0..scene.bridges.len()).collect();
        let placed = place_tags(
            &scene,
            &view,
            &raw_tags,
            &[],
            &[],
            &order,
            |_| false,
            |_| 0.0,
            Some((1280.0, 800.0)),
        );
        let boxes: Vec<Bounds<f32>> = placed.into_iter().flatten().map(|p| p.bounds).collect();
        assert!(!boxes.is_empty());
        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                assert!(
                    !overlaps(&boxes[i], &boxes[j], 0.0),
                    "bridge tags {i} and {j} overlapped: {:?} vs {:?}",
                    boxes[i],
                    boxes[j]
                );
            }
        }
    }

    #[test]
    fn spoken_headline_and_callouts_match_desktop_parity() {
        let index = sample_index();
        let reqs = Requests::default();
        let mut engine = SceneEngine::build(&index, &reqs, None, None, LayoutKind::Exact);
        engine.project_name = "Astrell".to_string();
        engine.scene = Some(fullstack_parts_scene(4));
        engine.block_meta.insert(
            BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            },
            BlockMeta {
                file: "client/src/main.tsx".to_string(),
                symbol: "main".to_string(),
                line: 1,
            },
        );
        let theme = ThemeTokens::static_noir();
        let frame = engine.build_frame(1280.0, 800.0, 5.0, &theme);

        assert_eq!(frame.headline_pieces.len(), 2);
        assert_eq!(frame.headline_pieces[0].text, "Astrell");
        assert_eq!(
            frame.headline_pieces[1].text,
            " is a web app that talks to its own server"
        );

        let texts: Vec<&str> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } | DrawOp::StyledLine { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"it starts here"));
        assert!(texts
            .iter()
            .any(|t| t.contains("line 1 of client/src/main.tsx")));
        assert!(texts
            .iter()
            .any(|t| t.contains("each bridge is one request")));
    }

    #[test]
    fn arrival_progresses_and_snaps_with_reduce_motion() {
        let index = sample_index();
        let reqs = Requests::default();
        let mut engine = SceneEngine::build(&index, &reqs, None, None, LayoutKind::Exact);
        engine.scene = Some(fullstack_parts_scene(2));
        let theme = ThemeTokens::static_noir();

        let early = engine.build_frame(1200.0, 800.0, 0.05, &theme);
        let settled = engine.build_frame(1200.0, 800.0, motion::BUILD_END + 0.1, &theme);
        assert!(early.ops.len() < settled.ops.len());
        assert!(early.needs_anim_frame);

        engine.reduce_motion = true;
        let reduced = engine.build_frame(1200.0, 800.0, 0.05, &theme);
        assert!(!reduced.needs_anim_frame);
        assert!(reduced.ops.len() >= settled.ops.len() - 2);
    }
}
