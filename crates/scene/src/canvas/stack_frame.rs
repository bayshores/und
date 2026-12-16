//! 3D isometric `StackScene` frame compiler for the Welcome screen's 3D Stack
//! preview, emitting the exact same `SceneFrame` (`Vec<DrawOp>`) as Desktop.

use und_core::layout_stack::{StackProjection, StackScene, SLAB};

use crate::canvas::camera::StackCamera;
use crate::canvas::draw_op::{CursorKind, DrawOp, SceneFrame, SceneStats};
use crate::theme::{ThemeMode, ThemeTokens};
use crate::types::{point, rgb, rgba, Hsla, Point};

struct StackColors {
    plate: Hsla,
    plate_side_x: Hsla,
    plate_side_z: Hsla,
    plate_edge: Hsla,
    band: Hsla,
    band_line: Hsla,
    side_x: Hsla,
    side_z: Hsla,
    edge: Hsla,
    tops: [Hsla; 4],
}

impl StackColors {
    fn of(theme: &ThemeTokens) -> Self {
        let light = theme.mode == ThemeMode::Light;
        let (top, hues, share) = if light {
            (0xFFFFFF, [0x7C5CD6, 0xC7487A, 0x1F9E8E, 0x5E6C8A], 0.22)
        } else {
            (0x3A3D4E, [0xB5A2F0, 0xE79BB6, 0x6FCFC0, 0x9AA6BF], 0.30)
        };
        let tops = hues.map(|hue| Hsla::from(rgb(mix_rgb(top, hue, share))));

        if light {
            Self {
                plate: rgba(0xFFFFFF4D).into(),
                plate_side_x: rgba(0x14171F14).into(),
                plate_side_z: rgba(0x14171F1F).into(),
                plate_edge: rgba(0x14171F2E).into(),
                band: rgba(0x14171F0B).into(),
                band_line: rgba(0x14171F33).into(),
                side_x: rgb(0xDAD5CA).into(),
                side_z: rgb(0xE9E5DC).into(),
                edge: rgba(0x14171F3D).into(),
                tops,
            }
        } else {
            Self {
                plate: rgba(0xFFFFFF0B).into(),
                plate_side_x: rgba(0xFFFFFF0D).into(),
                plate_side_z: rgba(0xFFFFFF17).into(),
                plate_edge: rgba(0xFFFFFF2B).into(),
                band: rgba(0xFFFFFF0B).into(),
                band_line: rgba(0xFFFFFF2E).into(),
                side_x: rgb(0x21222D).into(),
                side_z: rgb(0x2C2E3C).into(),
                edge: rgba(0xFFFFFF42).into(),
                tops,
            }
        }
    }
}

/// Linearly interpolates `share` of the way from `a` to `b` in 24-bit RGB.
fn mix_rgb(a: u32, b: u32, share: f32) -> u32 {
    let channel = |shift: u32| {
        let from = ((a >> shift) & 0xFF) as f32;
        let to = ((b >> shift) & 0xFF) as f32;
        ((from * (1.0 - share) + to * share).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Compiles a `StackScene` (from `und_core::layout_stack::build_stack` or `stress_scene`)
/// into a `SceneFrame` of `DrawOp` operations matching Desktop's Welcome 3D stack.
pub fn build_stack_frame(
    scene: &StackScene,
    camera: StackCamera,
    width: f32,
    height: f32,
    theme: &ThemeTokens,
) -> SceneFrame {
    let colors = StackColors::of(theme);
    let proj = StackProjection::new(camera.turn, camera.tilt);
    let (base_scale, (cx, cy)) = proj.fit(scene, width * 0.88, height * 0.84);
    let scale = base_scale * camera.zoom;
    let mid_x = scene.width * 0.5;
    let mid_z = scene.depth * 0.5;

    let at = |x: f32, y: f32, z: f32| -> Point<f32> {
        let (px, py) = proj.project(x - mid_x, y, z - mid_z);
        point(
            cx + camera.pan_x + px * scale,
            cy + camera.pan_y + py * scale,
        )
    };

    let mut ops = Vec::with_capacity(scene.floors.len() * 32);
    let mut total_blocks = 0usize;
    let mut non_empty_floors = 0usize;
    let depth = scene.depth;
    let side_z = if proj.sees_low_z() { 0.0 } else { depth };

    // Draw bottom floor first so upper floors layer cleanly above what is under them.
    for (fi, floor) in scene.floors.iter().enumerate().rev() {
        if floor.blocks.is_empty() {
            continue;
        }
        non_empty_floors += 1;
        let y = floor.base_y;
        let (x0, x1) = (floor.x0, floor.x1);
        let side_x = if proj.sees_low_x() { x0 } else { x1 };

        // Translucent plate sides facing the viewer, then plate top.
        ops.push(DrawOp::polygon(
            vec![
                at(side_x, y, 0.0),
                at(side_x, y, depth),
                at(side_x, y - SLAB, depth),
                at(side_x, y - SLAB, 0.0),
            ],
            colors.plate_side_x,
            None,
        ));
        ops.push(DrawOp::polygon(
            vec![
                at(x0, y, side_z),
                at(x1, y, side_z),
                at(x1, y - SLAB, side_z),
                at(x0, y - SLAB, side_z),
            ],
            colors.plate_side_z,
            None,
        ));
        let plate = vec![
            at(x0, y, 0.0),
            at(x1, y, 0.0),
            at(x1, y, depth),
            at(x0, y, depth),
        ];
        ops.push(DrawOp::polygon(plate.clone(), colors.plate, None));

        // Alternating band tint and band divider lines inside this floor's span.
        for (band_number, band) in scene.bands.iter().enumerate() {
            if band.x0 < x0 || band.x1 > x1 {
                continue;
            }
            if band_number % 2 == 1 {
                ops.push(DrawOp::polygon(
                    vec![
                        at(band.x0, y, 0.0),
                        at(band.x1, y, 0.0),
                        at(band.x1, y, depth),
                        at(band.x0, y, depth),
                    ],
                    colors.band,
                    None,
                ));
            }
            if band.x0 > x0 {
                ops.push(DrawOp::line(
                    at(band.x0, y, 0.0),
                    at(band.x0, y, depth),
                    1.0,
                    colors.band_line,
                ));
            }
        }

        ops.push(DrawOp::ring(plate, 1.0, colors.plate_edge));
        // Faint full-building outline so bands align visually across floors.
        ops.push(DrawOp::ring(
            vec![
                at(0.0, y, 0.0),
                at(scene.width, y, 0.0),
                at(scene.width, y, depth),
                at(0.0, y, depth),
            ],
            1.0,
            colors.band,
        ));

        let top_color = colors.tops[fi % 4];
        for bi in floor.paint_order(&proj) {
            let b = &floor.blocks[bi];
            total_blocks += 1;
            let (bx0, bx1) = (b.x, b.x + b.width);
            let (bz0, bz1) = (b.z, b.z + b.depth);
            let (y0, y1) = (y, y + b.height);
            let bx = if proj.sees_low_x() { bx0 } else { bx1 };
            let bz = if proj.sees_low_z() { bz0 } else { bz1 };

            ops.push(DrawOp::polygon(
                vec![
                    at(bx, y0, bz0),
                    at(bx, y0, bz1),
                    at(bx, y1, bz1),
                    at(bx, y1, bz0),
                ],
                colors.side_x,
                None,
            ));
            ops.push(DrawOp::polygon(
                vec![
                    at(bx0, y0, bz),
                    at(bx1, y0, bz),
                    at(bx1, y1, bz),
                    at(bx0, y1, bz),
                ],
                colors.side_z,
                None,
            ));
            ops.push(DrawOp::polygon(
                vec![
                    at(bx0, y1, bz0),
                    at(bx1, y1, bz0),
                    at(bx1, y1, bz1),
                    at(bx0, y1, bz1),
                ],
                top_color,
                Some(colors.edge),
            ));
        }
    }

    SceneFrame {
        width,
        height,
        bg: rgb(theme.canvas_bg).to_css_rgba(),
        dot: String::new(),
        headline: String::new(),
        headline_pieces: Vec::new(),
        subtitle: None,
        ops,
        hits: Vec::new(),
        cursor: CursorKind::Grab,
        needs_anim_frame: false,
        stats: SceneStats {
            grounds: non_empty_floors,
            slabs: non_empty_floors,
            blocks: total_blocks,
            bridges: 0,
            layout: "stack".to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::layout_stack::stress_scene;

    #[test]
    fn stack_frame_draws_bottom_floor_first_with_translucent_plates() {
        let scene = stress_scene(4);
        let non_empty: Vec<usize> = scene
            .floors
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.blocks.is_empty())
            .map(|(i, _)| i)
            .collect();
        assert!(
            non_empty.len() >= 2,
            "stress_scene should have >= 2 non-empty floors"
        );

        let theme = ThemeTokens::static_noir();
        let frame = build_stack_frame(&scene, StackCamera::default(), 800.0, 600.0, &theme);
        assert!(!frame.ops.is_empty());
        assert!(frame.dot.is_empty());

        let colors = StackColors::of(&theme);
        let top_fi = non_empty[0];
        let bottom_fi = *non_empty.last().unwrap();
        assert_ne!(
            top_fi % 4,
            bottom_fi % 4,
            "top and bottom floors should have distinct tint indices"
        );

        let bottom_top_css = colors.tops[bottom_fi % 4].to_css_rgba();
        let top_top_css = colors.tops[top_fi % 4].to_css_rgba();

        let bottom_pos = frame
            .ops
            .iter()
            .position(|op| matches!(op, DrawOp::Polygon { fill, .. } if fill == &bottom_top_css))
            .expect("bottom floor block roof should be present");
        let top_pos = frame
            .ops
            .iter()
            .rposition(|op| matches!(op, DrawOp::Polygon { fill, .. } if fill == &top_top_css))
            .expect("top floor block roof should be present");
        assert!(
            bottom_pos < top_pos,
            "bottom floor ({bottom_pos}) must be drawn before top floor ({top_pos})"
        );
    }
}
