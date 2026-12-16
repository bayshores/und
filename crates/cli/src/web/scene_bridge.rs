//! Bridges `und_scene::canvas::engine::SceneEngine` and `build_stack_frame` to
//! HTTP JSON endpoints (`/api/scene/frame`, `/api/scene/input`, `/api/welcome/stack/frame`).

use serde::Deserialize;
use serde_json::{json, Value};
use und_core::commands::Commands;
use und_core::explain::Explained;
use und_core::layout_stack::StackScene;
use und_core::requests::Requests;
use und_core::view::GraphIndex;
use und_scene::canvas::camera::StackCamera;
use und_scene::canvas::draw_op::SceneFrame;
use und_scene::canvas::engine::{
    AgentBadge, ChangesOverlay, LayoutKind, LightsOverlay, QuizChoiceBadge, SceneEngine,
    ScreenPost, TabFocus, WalkOverlay, WordingKind,
};
use und_scene::canvas::stack_frame::build_stack_frame;
use und_scene::theme::ThemeTokens;

pub struct SceneBridge {
    pub engine: SceneEngine,
}

impl SceneBridge {
    pub fn new(
        project_name: String,
        index: &GraphIndex,
        requests: &Requests,
        commands: Option<&Commands>,
        explained: Option<&Explained>,
    ) -> Self {
        let initial_layout = match explained {
            Some(exp) if !exp.features.is_empty() => match exp.recipe.arrangement {
                und_core::explain::Arrangement::Strips => LayoutKind::Strips,
                und_core::explain::Arrangement::Islands => LayoutKind::Islands,
                und_core::explain::Arrangement::Building => LayoutKind::Building,
            },
            _ => LayoutKind::Exact,
        };
        let mut engine = SceneEngine::build(index, requests, commands, explained, initial_layout);
        engine.project_name = project_name;
        engine.rebuild_scene(index, requests, commands, explained, initial_layout);
        Self { engine }
    }

    pub fn render_frame(
        &mut self,
        width: f32,
        height: f32,
        t: f32,
        reduce_motion: bool,
        theme: &ThemeTokens,
    ) -> SceneFrame {
        self.engine.reduce_motion = reduce_motion;
        self.engine.build_frame(width, height, t, theme)
    }

    pub fn apply_input(
        &mut self,
        input: SceneInput,
        index: &GraphIndex,
        requests: &Requests,
        commands: Option<&Commands>,
        explained: Option<&Explained>,
        theme: &ThemeTokens,
    ) -> Value {
        let width = input.width.unwrap_or(1200.0).max(200.0);
        let height = input.height.unwrap_or(800.0).max(200.0);
        let t = input.t.unwrap_or(0.0);
        if let Some(rm) = input.reduce_motion {
            self.engine.reduce_motion = rm;
        }

        let mut clicked = None;
        match input.kind.as_str() {
            "pointer_move" => {
                if let (Some(x), Some(y)) = (input.x, input.y) {
                    self.engine.hovered = self.engine.hit_test(x, y);
                }
            }
            "pointer_down" => {
                self.engine.pressed = true;
                if let (Some(x), Some(y)) = (input.x, input.y) {
                    self.engine.hovered = self.engine.hit_test(x, y);
                }
            }
            "pointer_up" => {
                self.engine.pressed = false;
                self.engine.dragging = false;
                if let (Some(x), Some(y)) = (input.x, input.y) {
                    let hit = self.engine.hit_test(x, y);
                    if hit.is_some() {
                        self.engine.selected = hit.clone();
                        clicked = hit;
                    }
                }
            }
            "orbit" => {
                self.engine.dragging = input.dragging.unwrap_or(false);
                if let (Some(dx), Some(dy)) = (input.dx, input.dy) {
                    self.engine.camera.orbit(dx, dy);
                }
            }
            "pan" => {
                self.engine.dragging = input.dragging.unwrap_or(false);
                if let (Some(dx), Some(dy)) = (input.dx, input.dy) {
                    self.engine.camera.pan(dx, dy);
                }
            }
            "wheel" => {
                if let Some(factor) = input.factor {
                    let cx = input.x.unwrap_or(width * 0.5);
                    let cy = input.y.unwrap_or(height * 0.5);
                    self.engine.camera.zoom_at(factor, cx, cy, width, height);
                }
            }
            "reset_camera" => {
                self.engine.camera.reset();
            }
            "set_layout" => {
                if let Some(layout) = input.layout {
                    self.engine
                        .rebuild_scene(index, requests, commands, explained, layout);
                }
            }
            "set_wording" => {
                if let Some(w) = input.wording {
                    self.engine.wording = w;
                }
            }
            "set_tab" => {
                if let Some(tab) = input.tab {
                    self.engine.tab = tab;
                    if tab != TabFocus::Quiz {
                        self.engine.quiz_badges.clear();
                    }
                    if tab != TabFocus::Story {
                        self.engine.story_files.clear();
                    }
                    if tab != TabFocus::Changes {
                        self.engine.changes.active = false;
                    }
                }
            }
            "set_walk" => {
                if let Some(walk) = input.walk {
                    self.engine.walk = walk;
                } else {
                    self.engine.walk = WalkOverlay::default();
                }
            }
            "set_story_files" => {
                self.engine.story_files = input.files.unwrap_or_default().into_iter().collect();
            }
            "set_pack_files" => {
                self.engine.pack_files = input.files.unwrap_or_default().into_iter().collect();
            }
            "set_quiz_badges" => {
                self.engine.quiz_badges = input.quiz_badges.unwrap_or_default();
            }
            "set_changes" => {
                self.engine.changes = input.changes.unwrap_or_default();
            }
            "set_lights" => {
                self.engine.lights = input.lights.unwrap_or_default();
            }
            "set_agent_badges" => {
                self.engine.agent_badges = input.agent_badges.unwrap_or_default();
            }
            "set_screens" => {
                self.engine.screens = input.screens.unwrap_or_default();
            }
            "clear_selection" => {
                self.engine.selected = None;
            }
            _ => {}
        }

        let frame = self.engine.build_frame(width, height, t, theme);
        json!({
            "frame": frame,
            "camera": self.engine.camera,
            "clicked": clicked,
            "hovered": self.engine.hovered,
            "selected": self.engine.selected,
        })
    }
}

pub fn render_welcome_stack_frame(
    scene: &StackScene,
    width: f32,
    height: f32,
    turn: f32,
    tilt: f32,
    theme: &ThemeTokens,
) -> SceneFrame {
    let camera = StackCamera {
        turn,
        tilt,
        zoom: 1.0,
        pan_x: 0.0,
        pan_y: 0.0,
    };
    build_stack_frame(scene, camera, width, height, theme)
}

#[derive(Debug, Deserialize)]
pub struct SceneInput {
    pub kind: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub t: Option<f32>,
    pub reduce_motion: Option<bool>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub dx: Option<f32>,
    pub dy: Option<f32>,
    pub factor: Option<f32>,
    pub dragging: Option<bool>,
    pub layout: Option<LayoutKind>,
    pub wording: Option<WordingKind>,
    pub tab: Option<TabFocus>,
    pub files: Option<Vec<String>>,
    pub walk: Option<WalkOverlay>,
    pub quiz_badges: Option<Vec<QuizChoiceBadge>>,
    pub changes: Option<ChangesOverlay>,
    pub lights: Option<LightsOverlay>,
    pub agent_badges: Option<Vec<AgentBadge>>,
    pub screens: Option<Vec<ScreenPost>>,
}
