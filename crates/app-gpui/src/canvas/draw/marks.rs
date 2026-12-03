//! The marks on the round buttons: rename, hide, next and back. Drawn by
//! und from solid straight-edged pieces on one 8 by 8 grid (no thin
//! strokes, no round caps), not taken from an icon set.
//!
//! A mark is placed by its box: the middle of the pieces' bounding box
//! lands on the middle of the button, so a mark that sits low or to one
//! side on the grid (the pencil) still stands in the middle of its circle.

use gpui::point;

use super::shape::Pt;

/// A grid point: (column, row), row 0 at the top.
type Cell = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkId {
    /// A chunky pencil cut from one slanted block and a point.
    Rename,
    /// An eye cut from slanted blocks, with a slash through it.
    Hide,
    /// A chevron pointing right.
    Next,
    /// A chevron pointing left.
    Back,
}

impl MarkId {
    pub const ALL: [MarkId; 4] = [MarkId::Rename, MarkId::Hide, MarkId::Next, MarkId::Back];

    /// The solid pieces of the mark, each a closed polygon on the grid.
    fn pieces(self) -> &'static [&'static [Cell]] {
        match self {
            MarkId::Rename => &[&[(2, 6), (6, 2), (8, 4), (4, 8)], &[(2, 6), (4, 8), (0, 8)]],
            MarkId::Hide => &[
                &[
                    (0, 4),
                    (3, 1),
                    (5, 1),
                    (8, 4),
                    (7, 4),
                    (5, 2),
                    (3, 2),
                    (1, 4),
                ],
                &[
                    (0, 4),
                    (1, 4),
                    (3, 6),
                    (5, 6),
                    (7, 4),
                    (8, 4),
                    (5, 7),
                    (3, 7),
                ],
                &[(3, 3), (5, 3), (5, 5), (3, 5)],
                &[(0, 1), (1, 0), (8, 7), (7, 8)],
            ],
            MarkId::Next => &[
                &[(1, 0), (3, 0), (7, 4), (5, 4)],
                &[(5, 4), (7, 4), (3, 8), (1, 8)],
            ],
            MarkId::Back => &[
                &[(7, 0), (5, 0), (1, 4), (3, 4)],
                &[(3, 4), (1, 4), (5, 8), (7, 8)],
            ],
        }
    }

    /// The box of the pieces on the grid: left, top, right, bottom.
    fn grid_box(self) -> (f32, f32, f32, f32) {
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in self.pieces().iter().flat_map(|piece| piece.iter()) {
            b = (
                b.0.min(x as f32),
                b.1.min(y as f32),
                b.2.max(x as f32),
                b.3.max(y as f32),
            );
        }
        b
    }
}

/// The mark's pieces on screen, `unit` px to a grid step, with the middle
/// of their box at `center`.
pub fn mark_polygons(mark: MarkId, center: Pt, unit: f32) -> Vec<Vec<Pt>> {
    let (left, top, right, bottom) = mark.grid_box();
    let (mid_x, mid_y) = ((left + right) / 2.0, (top + bottom) / 2.0);
    mark.pieces()
        .iter()
        .map(|piece| {
            piece
                .iter()
                .map(|&(x, y)| {
                    point(
                        center.x + (x as f32 - mid_x) * unit,
                        center.y + (y as f32 - mid_y) * unit,
                    )
                })
                .collect()
        })
        .collect()
}

/// The box of a mark's pieces on screen: left, top, right, bottom.
pub fn mark_box(pieces: &[Vec<Pt>]) -> (f32, f32, f32, f32) {
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pieces.iter().flatten() {
        b = (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y));
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_stands_in_the_middle_of_its_button_within_half_a_pixel() {
        for mark in MarkId::ALL {
            for unit in [1.5_f32, 1.8, 2.0, 2.5] {
                let center = point(100.0, 50.0);
                let (left, top, right, bottom) = mark_box(&mark_polygons(mark, center, unit));
                let (mid_x, mid_y) = ((left + right) / 2.0, (top + bottom) / 2.0);
                assert!((mid_x - center.x).abs() <= 0.5, "{mark:?} x {mid_x}");
                assert!((mid_y - center.y).abs() <= 0.5, "{mark:?} y {mid_y}");
            }
        }
    }

    #[test]
    fn the_pencil_was_low_on_its_grid_and_is_lifted() {
        // On the grid the pencil's box is rows 2 to 8: its middle is a
        // whole unit under the grid's middle. Placed by its box it is not.
        assert_eq!(MarkId::Rename.grid_box(), (0.0, 2.0, 8.0, 8.0));
        let (_, top, _, bottom) = mark_box(&mark_polygons(MarkId::Rename, point(0.0, 0.0), 1.8));
        assert!((top + bottom).abs() < 1e-4);
    }

    #[test]
    fn a_mark_fits_in_less_than_half_of_a_thirty_two_pixel_circle() {
        for mark in MarkId::ALL {
            let (left, top, right, bottom) = mark_box(&mark_polygons(mark, point(0.0, 0.0), 1.8));
            assert!(right - left <= 16.0 && bottom - top <= 16.0, "{mark:?}");
            assert!(right - left >= 8.0 && bottom - top >= 8.0, "{mark:?}");
        }
    }
}
