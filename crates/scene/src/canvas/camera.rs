//! 3D isometric camera and viewport projection matching Desktop's `FIRST_CAMERA`
//! (`turn: 45.0, tilt: 35.264, zoom: 1.0`).

use serde::{Deserialize, Serialize};
use und_core::layout_parts::{Box3, PartsScene};
use und_core::layout_stack::StackProjection;

use crate::types::{point, Point};

/// The camera of board A1: the two ground axes at 30 degrees to the
/// horizontal, one unit up as long as one unit along them.
pub const FIRST_CAMERA: StackCamera = StackCamera {
    turn: 45.0,
    tilt: 35.264,
    zoom: 1.0,
    pan_x: 0.0,
    pan_y: 0.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StackCamera {
    pub turn: f32,
    pub tilt: f32,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl Default for StackCamera {
    fn default() -> Self {
        FIRST_CAMERA
    }
}

impl StackCamera {
    pub fn clamped(mut self) -> Self {
        self.tilt = self.tilt.clamp(12.0, 82.0);
        self.zoom = self.zoom.clamp(0.35, 6.0);
        self.turn = self.turn.rem_euclid(360.0);
        self
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.turn = (self.turn + dx * 0.45).rem_euclid(360.0);
        self.tilt = (self.tilt + dy * 0.35).clamp(12.0, 82.0);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.pan_x += dx;
        self.pan_y += dy;
    }

    pub fn zoom_at(&mut self, factor: f32, cursor_x: f32, cursor_y: f32, width: f32, height: f32) {
        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * factor).clamp(0.35, 6.0);
        let ratio = new_zoom / old_zoom.max(0.001);
        let cx = width * 0.5;
        let cy = height * 0.5;
        self.pan_x = (cursor_x - cx) - ((cursor_x - cx) - self.pan_x) * ratio;
        self.pan_y = (cursor_y - cy) - ((cursor_y - cy) - self.pan_y) * ratio;
        self.zoom = new_zoom;
    }

    pub fn reset(&mut self) {
        *self = FIRST_CAMERA;
    }
}

/// How the 3D scene lands on screen in logical pixels for a given frame.
#[derive(Clone, Copy, Debug)]
pub struct FrameView {
    pub projection: StackProjection,
    pub left: f32,
    pub top: f32,
    pub scale: f32,
    pub middle: (f32, f32),
}

impl FrameView {
    /// Fits `scene` into `(width, height)` with margins matching Desktop's A1 framing.
    pub fn fit(scene: &PartsScene, camera: StackCamera, width: f32, height: f32) -> Option<Self> {
        let proj = StackProjection::new(camera.turn, camera.tilt);
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        let mut any = false;
        for g in &scene.grounds {
            any = true;
            min_x = min_x.min(g.area.x);
            max_x = max_x.max(g.area.x + g.area.width);
            min_z = min_z.min(g.area.z);
            max_z = max_z.max(g.area.z + g.area.depth);
        }
        if !any {
            return None;
        }
        let mid_x = (min_x + max_x) * 0.5;
        let mid_z = (min_z + max_z) * 0.5;

        let mut p_min_x = f32::INFINITY;
        let mut p_max_x = f32::NEG_INFINITY;
        let mut p_min_y = f32::INFINITY;
        let mut p_max_y = f32::NEG_INFINITY;

        let mut include_box = |b: &Box3| {
            for (cx, cy, cz) in b.corners() {
                let (px, py) = proj.project(cx - mid_x, cy, cz - mid_z);
                p_min_x = p_min_x.min(px);
                p_max_x = p_max_x.max(px);
                p_min_y = p_min_y.min(py);
                p_max_y = p_max_y.max(py);
            }
        };
        for g in &scene.grounds {
            include_box(&g.area);
            for s in &g.slabs {
                if s.drawn {
                    include_box(&s.area);
                }
                for b in &s.blocks {
                    include_box(&b.area);
                }
            }
        }
        for br in &scene.bridges {
            include_box(&br.area);
        }

        let span_x = (p_max_x - p_min_x).max(1.0);
        let span_y = (p_max_y - p_min_y).max(1.0);
        let avail_w = (width - 96.0).max(120.0);
        let avail_h = (height - 200.0).max(120.0);
        let base_scale = (avail_w / span_x).min(avail_h / span_y).min(2.2);
        let scale = base_scale * camera.zoom;

        let center_px = (p_min_x + p_max_x) * 0.5;
        let center_py = (p_min_y + p_max_y) * 0.5;
        let left = width * 0.5 - center_px * scale + camera.pan_x;
        let top = height * 0.5 + 14.0 - center_py * scale + camera.pan_y;

        Some(Self {
            projection: proj,
            left,
            top,
            scale,
            middle: (mid_x, mid_z),
        })
    }

    #[inline]
    pub fn at(&self, x: f32, y: f32, z: f32) -> Point<f32> {
        let (px, py) = self
            .projection
            .project(x - self.middle.0, y, z - self.middle.1);
        point(self.left + px * self.scale, self.top + py * self.scale)
    }

    #[inline]
    pub fn depth(&self, x: f32, z: f32) -> f32 {
        self.projection
            .distance(x - self.middle.0, z - self.middle.1)
    }

    /// Projects the 3 visible faces of a `Box3` (top, x-side, z-side) in screen space.
    /// `lift_px` shifts the box vertically in screen pixels (positive = upward).
    pub fn box_faces(
        &self,
        b: &Box3,
        lift_px: f32,
    ) -> (Vec<Point<f32>>, Vec<Point<f32>>, Vec<Point<f32>>) {
        let x0 = b.x;
        let x1 = b.x + b.width;
        let y0 = b.y;
        let y1 = b.y + b.height;
        let z0 = b.z;
        let z1 = b.z + b.depth;

        let p = |x: f32, y: f32, z: f32| {
            let mut pt = self.at(x, y, z);
            pt.y -= lift_px;
            pt
        };

        let top = vec![p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)];

        // Side across z (faces viewer at low z or high z depending on turn)
        let z_face_val = if self.projection.sees_low_z() { z0 } else { z1 };
        let z_side = vec![
            p(x0, y1, z_face_val),
            p(x1, y1, z_face_val),
            p(x1, y0, z_face_val),
            p(x0, y0, z_face_val),
        ];

        // Side across x (faces viewer at low x or high x depending on turn)
        let x_face_val = if self.projection.sees_low_x() { x0 } else { x1 };
        let x_side = vec![
            p(x_face_val, y1, z0),
            p(x_face_val, y1, z1),
            p(x_face_val, y0, z1),
            p(x_face_val, y0, z0),
        ];

        (top, z_side, x_side)
    }
}
