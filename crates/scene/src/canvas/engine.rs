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
use und_core::layout_parts::{
    build_parts, layout_general, BlockRef, Box3, GroundSide, PartsScene,
};
use und_core::requests::Requests;
use und_core::view::GraphIndex;

use crate::canvas::camera::{FrameView, StackCamera, FIRST_CAMERA};
use crate::canvas::colors::{brighten, faded, faces_of, PartsColors};
use crate::canvas::draw_op::{CursorKind, DrawOp, HitRegion, HitTarget, SceneFrame, SceneStats};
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
    pub headline: String,
    pub subtitle: Option<String>,
    block_meta: BTreeMap<BlockRef, BlockMeta>,
    slab_files: BTreeMap<(usize, usize), String>,
    bridge_files: BTreeMap<usize, (String, String)>,
    feature_names: BTreeMap<usize, String>,
    last_hits: Vec<HitRegion>,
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
            headline: String::new(),
            subtitle: None,
            block_meta: BTreeMap::new(),
            slab_files: BTreeMap::new(),
            bridge_files: BTreeMap::new(),
            feature_names: BTreeMap::new(),
            last_hits: Vec::new(),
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

            let part_names: Vec<&str> = s.grounds.iter().map(|g| g.name.as_str()).collect();
            self.headline = if !s.bridges.is_empty() && part_names.len() >= 2 {
                format!(
                    "{} talks to {} across {} requests",
                    part_names[0],
                    part_names[1],
                    s.bridges.len()
                )
            } else if !self.feature_names.is_empty()
                && matches!(
                    resolved_layout,
                    LayoutKind::Strips | LayoutKind::Islands | LayoutKind::Building
                )
            {
                format!(
                    "{} features mapped across this project",
                    self.feature_names.len()
                )
            } else {
                format!(
                    "{} parts · {} blocks",
                    s.grounds.len(),
                    self.block_meta.len()
                )
            };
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
        let colors = PartsColors::of(theme);
        let mut ops: Vec<DrawOp> = Vec::with_capacity(512);
        let mut hits: Vec<HitRegion> = Vec::with_capacity(128);
        let mut stats = SceneStats {
            layout: self.layout.as_str().to_string(),
            ..Default::default()
        };

        let Some(ref scene) = self.scene else {
            return SceneFrame {
                width,
                height,
                bg: colors.canvas.to_css_rgba(),
                dot: colors.canvas_dot.to_css_rgba(),
                headline: self.headline.clone(),
                subtitle: self.subtitle.clone(),
                ops,
                hits,
                cursor: CursorKind::Default,
                needs_anim_frame: false,
                stats,
            };
        };

        let Some(view) = FrameView::fit(scene, self.camera, width, height) else {
            return SceneFrame {
                width,
                height,
                bg: colors.canvas.to_css_rgba(),
                dot: colors.canvas_dot.to_css_rgba(),
                headline: self.headline.clone(),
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

        for &gi in &ground_order {
            let g = &scene.grounds[gi];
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
            push_box(&mut ops, &view, &g.area, g_faces, 0.0);

            // Ground / feature label at the front-left corner
            let label_pt = view.at(g.area.x + 8.0, g.area.y + g.area.height, g.area.z + g.area.depth + 10.0);
            let label_text = g
                .feature
                .and_then(|fi| self.feature_names.get(&fi).cloned())
                .unwrap_or_else(|| g.name.clone());
            let label_color = if g.feature.is_some() {
                colors.text
            } else {
                colors.part_color(g.side)
            };
            ops.push(DrawOp::text(
                label_text.clone(),
                point(label_pt.x, label_pt.y),
                14.0,
                19.0,
                label_color,
                FontWeight::BOLD,
                false,
                halo,
                false,
            ));
            if let Some(fi) = g.feature {
                hits.push(HitRegion {
                    target: HitTarget::Feature {
                        ground: gi,
                        feature_index: fi,
                        name: label_text.clone(),
                    },
                    bounds: Bounds::new(
                        point(label_pt.x - 6.0, label_pt.y - 4.0),
                        size((label_text.len() as f32 * 8.5).max(80.0), 26.0),
                    ),
                });
            }
        }

        // 2. Slabs (drawn slabs only, back-to-front)
        let mut slabs: Vec<(usize, usize, f32)> = Vec::new();
        for (gi, g) in scene.grounds.iter().enumerate() {
            for (si, s) in g.slabs.iter().enumerate() {
                if s.drawn {
                    let d = view.depth(s.area.x + s.area.width * 0.5, s.area.z + s.area.depth * 0.5);
                    slabs.push((gi, si, d));
                }
            }
        }
        slabs.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
        stats.slabs = slabs.len();

        for (gi, si, _) in slabs {
            let s = &scene.grounds[gi].slabs[si];
            let s_faces = if focus_active {
                faded(colors.slab, 0.72)
            } else {
                colors.slab
            };
            push_box(&mut ops, &view, &s.area, s_faces, 0.0);

            if let Some(path) = self.slab_files.get(&(gi, si)) {
                let short = path.rsplit('/').next().unwrap_or(path);
                let pt = view.at(s.area.x + 4.0, s.area.y + s.area.height, s.area.z + s.area.depth + 4.0);
                ops.push(DrawOp::text(
                    short.to_string(),
                    point(pt.x, pt.y),
                    10.5,
                    14.0,
                    colors.text_quiet.opacity(0.85),
                    FontWeight::NORMAL,
                    true,
                    halo,
                    false,
                ));
            }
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

        for (bi, _) in bridge_order {
            let br = &scene.bridges[bi];
            let is_hovered = matches!(self.hovered, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_selected = matches!(self.selected, Some(HitTarget::Bridge { index, .. }) if index == bi);
            let is_walk_bridge = self.walk.active && self.walk.bridge_index == Some(bi);

            let lift = if is_walk_bridge || is_selected {
                4.0
            } else if is_hovered {
                if self.pressed { -2.5 } else { 4.0 }
            } else {
                0.0
            };

            let mut faces = colors.bridge;
            if is_walk_bridge || is_selected || is_hovered {
                faces = brighten(faces, 0.25);
            } else if focus_active {
                faces = faded(faces, 0.28);
            }

            let top_poly = push_box(&mut ops, &view, &br.area, faces, lift);

            // Traveling light pulse along active or idle bridges
            if !focus_active || is_walk_bridge || is_hovered || is_selected {
                let phase = ((t * 0.35 + (bi as f32) * 0.23) % 1.0).abs();
                let lx = br.area.x + br.area.width * 0.5;
                let ly = br.area.y + br.area.height + 0.5;
                let lz = br.area.z + br.area.depth * phase;
                let lp = view.at(lx, ly, lz);
                ops.push(DrawOp::ellipse(
                    point(lp.x, lp.y - lift),
                    3.2,
                    2.2,
                    colors.light.opacity(0.9),
                ));
            }

            // Bridge pill tag above midpoint
            let mid = view.at(
                br.area.x + br.area.width * 0.5,
                br.area.y + br.area.height,
                br.area.z + br.area.depth * 0.5,
            );
            let method = br.method.clone().unwrap_or_else(|| "REQ".to_string());
            let tag_label = format!("{} {}", method, br.path);
            let tag_w = (tag_label.len() as f32 * 6.8 + 16.0).clamp(56.0, 220.0);
            let tag_h = 20.0;
            let tag_bounds = Bounds::new(
                point(mid.x - tag_w * 0.5, mid.y - 24.0 - lift),
                size(tag_w, tag_h),
            );
            let tag_alpha = if focus_active && !is_walk_bridge && !is_hovered && !is_selected {
                0.35
            } else {
                1.0
            };
            ops.push(DrawOp::rect(
                tag_bounds,
                6.0,
                colors.tag_fill.opacity(tag_alpha),
                Some(if is_walk_bridge || is_selected {
                    colors.accent
                } else {
                    colors.tag_edge.opacity(tag_alpha)
                }),
            ));
            ops.push(DrawOp::text(
                tag_label,
                point(tag_bounds.center().x, tag_bounds.origin.y + 3.0),
                11.0,
                14.0,
                colors.bridge_word.opacity(tag_alpha),
                FontWeight::SEMIBOLD,
                true,
                None,
                true,
            ));

            let (from_file, to_file) = self
                .bridge_files
                .get(&bi)
                .cloned()
                .unwrap_or_default();
            let hit_bounds = polygon_bounds(&top_poly).union(&tag_bounds);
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

        // 4. Blocks (back-to-front by center depth)
        let mut blocks: Vec<(BlockRef, f32)> = Vec::new();
        for (gi, g) in scene.grounds.iter().enumerate() {
            for (si, s) in g.slabs.iter().enumerate() {
                for (bi, b) in s.blocks.iter().enumerate() {
                    let d = view.depth(b.area.x + b.area.width * 0.5, b.area.z + b.area.depth * 0.5);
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

        // Map file -> screen top center for overlays (quiz badges, walk flags, agent badges, screens)
        let mut block_tops: Vec<(BlockRef, BlockMeta, Point<f32>, Vec<Point<f32>>)> = Vec::new();

        for (bref, _) in blocks {
            let g = &scene.grounds[bref.ground];
            let s = &g.slabs[bref.slab];
            let b = &s.blocks[bref.block];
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

            // Changes tab tinting (1:1 with Desktop)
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

            // Lights On overlay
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

            let lift = if is_walk_current || is_selected {
                3.5
            } else if is_hovered {
                if self.pressed { -3.5 } else { 2.5 }
            } else {
                0.0
            };

            // Subtle ground shadow when lifted
            if lift > 0.5 {
                let base_c = view.at(b.area.x + b.area.width * 0.5, b.area.y, b.area.z + b.area.depth * 0.5);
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

            let top_poly = push_box(&mut ops, &view, &b.area, faces, lift);

            // Crisp focus / selection / dimmed ring around the top face
            if is_selected || is_walk_current || is_story || is_pack {
                ops.push(DrawOp::ring(top_poly.clone(), 2.2, colors.accent));
            } else if self.lights.active && self.lights.dimmed_files.contains(&meta.file) {
                ops.push(DrawOp::ring(top_poly.clone(), 2.0, colors.warning));
            }

            // Block symbol label centered on top face
            let top_center = view.at(
                b.area.x + b.area.width * 0.5,
                b.area.y + b.area.height,
                b.area.z + b.area.depth * 0.5,
            );
            let label_pt = point(top_center.x, top_center.y - lift - 6.0);
            let display_name = truncate_label(&meta.symbol, 16);
            let name_alpha = if focus_active && !has_focus && walk_stop_idx.is_none() && !is_hovered {
                0.32
            } else {
                0.96
            };
            ops.push(DrawOp::text(
                display_name,
                label_pt,
                10.5,
                13.0,
                colors.text.opacity(name_alpha),
                if is_selected || is_walk_current {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                },
                true,
                halo,
                true,
            ));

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

            block_tops.push((bref, meta, point(top_center.x, top_center.y - lift), top_poly));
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
            if let Some((_, _, top_pt, _)) = block_tops.iter().find(|(_, m, _, _)| m.file == badge.file)
            {
                let label = format!("{} · {}", badge.agent, badge.action);
                let bw = (label.len() as f32 * 6.5 + 16.0).clamp(64.0, 180.0);
                let bounds = Bounds::new(point(top_pt.x - bw * 0.5, top_pt.y - 40.0), size(bw, 20.0));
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
            if let Some((_, _, top_pt, _)) = block_tops
                .iter()
                .find(|(_, m, _, _)| m.file == screen.file && (screen.symbol.is_empty() || m.symbol == screen.symbol))
            {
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

        SceneFrame {
            width,
            height,
            bg: colors.canvas.to_css_rgba(),
            dot: colors.canvas_dot.to_css_rgba(),
            headline: self.headline.clone(),
            subtitle: self.subtitle.clone(),
            ops,
            hits,
            cursor,
            needs_anim_frame: !scene.bridges.is_empty(),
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
}
