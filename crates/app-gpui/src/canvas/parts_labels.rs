//! Screen-space placement and de-overlapping for file names, block roof names,
//! bridge tags, ground labels (including 3D orbit clearance), and feature names.

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::{Box3, PartsScene};

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_features as features;
use crate::canvas::parts_frame::{
    name_fit, roof_middle, DrawOp, FrameView, Measure, PartsWords, Thing, BLOCK_NAME_SIZE, EDGE,
    GROUND_NAME_HEIGHT, LINE_TOP, MIN_NAME_SHRINK, TAG_BLOCK_CLEAR, TAG_GAP, TAG_HEIGHT,
    TAG_NAME_GAP, TAG_RISE, TAG_SIZE,
};
use crate::canvas::parts_geom::{box_outline, overlaps, BoundedHull};
use crate::canvas::parts_looks as looks;

/// Where a file name of `width` goes beside its slab, whose bottom corners on
/// screen are `corners`: below the corner farthest left, else below another
/// corner, else nudged outward from one, wherever no block or bridge hull
/// covers it, and between the window's `sides` (the left and right x a name
/// keeps within). A name with no such place gets `None` (#506, #507).
pub(crate) fn file_name_place(
    corners: &[Pt; 4],
    width: f32,
    blocks: &[BoundedHull],
    bridges: &[BoundedHull],
    sides: (f32, f32),
) -> Option<Pt> {
    file_name_place_if(corners, width, blocks, bridges, sides, |_| true)
}

/// Like [`file_name_place`], also requiring `extra_free` to hold for the full
/// name box (so a file name moved off a tray's leader stays off the leader and
/// off every other name, #512).
pub(crate) fn file_name_place_if(
    corners: &[Pt; 4],
    width: f32,
    blocks: &[BoundedHull],
    bridges: &[BoundedHull],
    sides: (f32, f32),
    extra_free: impl Fn(&Bounds<f32>) -> bool,
) -> Option<Pt> {
    let place = |corner: Pt| point(corner.x - width / 2.0, corner.y + 14.0 - 9.0);
    let free = |at: Pt| {
        let r = Bounds {
            origin: point(at.x, at.y + 3.0),
            size: size(width, 12.0),
        };
        let full = Bounds {
            origin: at,
            size: size(width, 18.0),
        };
        at.x >= sides.0
            && at.x + width <= sides.1
            && !blocks.iter().any(|h| h.meets_rect(&r))
            && !bridges.iter().any(|h| h.meets_rect(&r))
            && extra_free(&full)
    };
    let mut order = *corners;
    // The corner farthest left first, the lower one of two alike.
    order.sort_by(|p, q| {
        p.x.round()
            .total_cmp(&q.x.round())
            .then(q.y.total_cmp(&p.y))
    });
    let center = point(
        (corners[0].x + corners[1].x + corners[2].x + corners[3].x) * 0.25,
        (corners[0].y + corners[1].y + corners[2].y + corners[3].y) * 0.25,
    );
    // Below each corner, then a little farther out from the slab's middle
    // each time, then sideways of that.
    for step in 0..=8 {
        for corner in &order {
            let (dx, dy) = (corner.x - center.x, corner.y - center.y);
            let length = (dx * dx + dy * dy).sqrt().max(1.0);
            let out = 8.0 * step as f32;
            let nudged = point(corner.x + dx / length * out, corner.y + dy / length * out);
            for side in [0.0, -1.0, 1.0] {
                let at = place(point(nudged.x + side * (width / 2.0 + 4.0), nudged.y));
                if free(at) {
                    return Some(at);
                }
            }
        }
    }
    None
}

/// Where each block's name lies on the screen when the picture is at rest: the
/// names `build_frame` draws there, a little smaller when a roof is narrow.
pub(crate) fn rest_block_names(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    measure: &dyn Measure,
) -> Vec<Bounds<f32>> {
    let by_feature = features::by_feature(scene);
    let mut names = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                let name = &words.blocks[g][s][b];
                if name.is_empty() {
                    continue;
                }
                let width = measure.width(name, BLOCK_NAME_SIZE, FontWeight::NORMAL, true);
                let a = block.area;
                let top = slab.area.y + slab.area.height + a.height;
                let Some(roof) = looks::name_face(view, &a, top) else {
                    continue;
                };
                let (k, middle) = match name_fit(&roof, width) {
                    Some(fit) => fit,
                    None if by_feature => (MIN_NAME_SHRINK, roof_middle(&roof)),
                    None => continue,
                };
                names.push(Bounds {
                    origin: point(middle.x - width * k / 2.0, middle.y - 9.0 * k),
                    size: size(width * k, 18.0 * k),
                });
            }
        }
    }
    names
}

/// A bridge tag placed on the screen: its text (full, or shortened with `…`
/// when a long path only fits shorter) and its pill box.
#[derive(Clone)]
pub(crate) struct TagPlace {
    pub bounds: Bounds<f32>,
    pub text: String,
}

/// The point at `share` (0 to 1) along a bridge's length, on its top.
pub(crate) fn bridge_point(a: Box3, share: f32) -> (f32, f32, f32) {
    if a.depth >= a.width {
        (a.x + a.width / 2.0, a.y + a.height, a.z + a.depth * share)
    } else {
        (a.x + a.width * share, a.y + a.height, a.z + a.depth / 2.0)
    }
}

/// Where along a bridge the gap between the grounds is: the middle of its
/// stretch that lies on no ground, else its middle.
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
        (Some(first), Some(last)) => (first + last) / 2.0,
        _ => 0.5,
    }
}

/// The places along a bridge to try for its tag, nearest the gap between the
/// grounds first.
fn tag_shares(scene: &PartsScene, bridge: Box3) -> Vec<f32> {
    let gap = gap_share(scene, bridge);
    let mut shares: Vec<f32> = (2..=38).map(|k| k as f32 / 40.0).collect();
    shares.sort_by(|a, b| (a - gap).abs().total_cmp(&(b - gap).abs()));
    shares.insert(0, gap);
    shares
}

/// Full text of a bridge tag, then progressively shorter forms ending in `…`
/// for long paths so a wide route can fit cleanly in the gap between grounds
/// (#512). Prefers natural separator boundaries (`/`, `-`, `_`, `.`) before
/// mid-word cuts and only shortens when doing so trims at least 3 chars.
pub(crate) fn tag_candidates(tag: &str) -> Vec<String> {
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
    // Natural word/segment boundaries first, longest to shortest.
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
    // Fallback steady character cuts for long unsegmented paths.
    let mut len = chars.len().saturating_sub(MIN_SAVED + 1);
    while len >= MIN_PATH {
        push_cut(len);
        len = len.saturating_sub(3);
    }
    out
}

/// Where each bridge's tag sits on the screen: clear of other tags (by
/// `TAG_GAP`), clear of all names in `avoid` (by `TAG_NAME_GAP`), and off
/// every block's outline (by `TAG_BLOCK_CLEAR`), trying the full name first
/// and shorter forms of long paths next (#512). A non-lit bridge with no free
/// place gets `None` (its full tag still shows while hovered, chosen or followed).
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_tags(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    avoid: &[Bounds<f32>],
    sides: Option<(f32, f32)>,
    order: &[usize],
    lit: impl Fn(usize) -> bool,
    lift_of: impl Fn(usize) -> f32,
    block_hulls: &[BoundedHull],
    measure: &dyn Measure,
) -> Vec<Option<TagPlace>> {
    let island = features::by_feature(scene) && !looks::shows_part_names(scene);
    let mut placed: Vec<Option<TagPlace>> = vec![None; scene.bridges.len()];
    let mut kept: Vec<Bounds<f32>> = Vec::new();
    for &b in order {
        let bridge = &scene.bridges[b];
        let is_lit = lit(b);
        let lift = lift_of(b);
        let shares = tag_shares(scene, bridge.area);
        let texts = if is_lit {
            vec![words.tags[b].clone()]
        } else {
            tag_candidates(&words.tags[b])
        };
        let bounds_for = |width: f32, share: f32, by: Pt| {
            let (x, y, z) = bridge_point(bridge.area, share);
            let middle = view.at(x, y, z);
            Bounds {
                origin: point(
                    middle.x - width / 2.0 + by.x,
                    middle.y - lift - TAG_RISE + by.y,
                ),
                size: size(width, TAG_HEIGHT),
            }
        };
        let inside = |mine: &Bounds<f32>| {
            sides
                .is_none_or(|(lo, hi)| mine.origin.x >= lo && mine.origin.x + mine.size.width <= hi)
        };
        let free_of_tags =
            |mine: &Bounds<f32>| !kept.iter().any(|other| overlaps(mine, other, TAG_GAP));
        let free_of_names = |mine: &Bounds<f32>| {
            !avoid
                .iter()
                .any(|other| overlaps(mine, other, TAG_NAME_GAP))
        };
        let off_blocks = |mine: &Bounds<f32>| {
            let padded = Bounds {
                origin: point(
                    mine.origin.x - TAG_BLOCK_CLEAR,
                    mine.origin.y - TAG_BLOCK_CLEAR,
                ),
                size: size(
                    mine.size.width + 2.0 * TAG_BLOCK_CLEAR,
                    mine.size.height + 2.0 * TAG_BLOCK_CLEAR,
                ),
            };
            !block_hulls.iter().any(|hull| hull.meets_rect(&padded))
        };
        let offsets_for = |width: f32| -> Vec<Pt> {
            if island {
                let (row, side) = (TAG_HEIGHT + TAG_GAP, width / 2.0 + 8.0);
                vec![
                    point(0.0, 0.0),
                    point(0.0, -row),
                    point(0.0, row),
                    point(-side, 0.0),
                    point(side, 0.0),
                    point(0.0, -2.0 * row),
                    point(0.0, 2.0 * row),
                    point(-side, -row),
                    point(side, row),
                ]
            } else {
                // Keep each tag centered on its own bridge; try slightly above
                // or below the usual TAG_RISE so long function names stay full
                // length in the open gap instead of prematurely truncating.
                vec![
                    point(0.0, 0.0),
                    point(0.0, -10.0),
                    point(0.0, 8.0),
                    point(0.0, -20.0),
                    point(0.0, 16.0),
                ]
            }
        };
        let mut chosen: Option<TagPlace> = None;
        // First pass: free of tags, free of names, and off all blocks.
        for text in &texts {
            let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
            let offsets = offsets_for(width);
            'search: for by in &offsets {
                for &share in &shares {
                    let mine = bounds_for(width, share, *by);
                    if inside(&mine)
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
        // On islands a bridge can be too short to sit completely off its
        // own island's blocks; allow a spot off all tags and names.
        if chosen.is_none() && island {
            for text in &texts {
                let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
                let offsets = offsets_for(width);
                'island_search: for by in &offsets {
                    for &share in &shares {
                        let mine = bounds_for(width, share, *by);
                        if inside(&mine) && free_of_tags(&mine) && free_of_names(&mine) {
                            chosen = Some(TagPlace {
                                bounds: mine,
                                text: text.clone(),
                            });
                            break 'island_search;
                        }
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }
        }
        // A hovered, chosen or followed bridge always shows its full tag,
        // picking the spot on it that covers the least.
        if chosen.is_none() && is_lit {
            let text = &words.tags[b];
            let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
            let overlap_area = |mine: &Bounds<f32>, list: &[Bounds<f32>]| -> f32 {
                list.iter()
                    .map(|other| {
                        let w = (mine.origin.x + mine.size.width)
                            .min(other.origin.x + other.size.width)
                            - mine.origin.x.max(other.origin.x);
                        let h = (mine.origin.y + mine.size.height)
                            .min(other.origin.y + other.size.height)
                            - mine.origin.y.max(other.origin.y);
                        w.max(0.0) * h.max(0.0)
                    })
                    .sum()
            };
            let score = |mine: &Bounds<f32>| -> (u8, f32) {
                let tier = if free_of_names(mine) && off_blocks(mine) {
                    0
                } else if free_of_names(mine) {
                    1
                } else {
                    2
                };
                let area = overlap_area(mine, avoid) + overlap_area(mine, &kept);
                (tier, area)
            };
            let best = shares
                .iter()
                .map(|&share| bounds_for(width, share, point(0.0, 0.0)))
                .min_by(|a, b| {
                    let (ta, aa) = score(a);
                    let (tb, ab) = score(b);
                    ta.cmp(&tb).then_with(|| aa.total_cmp(&ab))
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

/// Where each bridge's tag sits when the picture is at rest.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tag_places_at_rest_with(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    rest_names: &[Bounds<f32>],
    avoid: &[Bounds<f32>],
    sides: Option<(f32, f32)>,
    block_hulls: &[BoundedHull],
    measure: &dyn Measure,
) -> Vec<Option<TagPlace>> {
    if scene.bridges.is_empty() {
        return Vec::new();
    }
    let mut names = rest_names.to_vec();
    names.extend_from_slice(avoid);
    let order: Vec<usize> = (0..scene.bridges.len()).collect();
    place_tags(
        scene,
        view,
        words,
        &names,
        sides,
        &order,
        |_| false,
        |_| 0.0,
        block_hulls,
        measure,
    )
}

/// Where ground `g`'s name starts on the screen: below the ground's front left
/// edge. On a picture by feature, each part's name once, below the front left
/// edge of all its strips (board B2). `None` when the ground has no name of
/// its own.
pub(crate) fn ground_name_at(scene: &PartsScene, view: &FrameView, g: usize) -> Option<Pt> {
    if !looks::shows_part_names(scene) {
        return None;
    }
    let a = if features::by_feature(scene) {
        features::names_side(scene, g)?
    } else {
        scene.grounds.get(g)?.area
    };
    let corners = [
        view.at(a.x, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z + a.depth),
        view.at(a.x, a.y, a.z + a.depth),
    ];
    let leftmost = (0..4)
        .min_by(|&p, &q| corners[p].x.total_cmp(&corners[q].x))
        .unwrap_or(0);
    // Of the two edges at the leftmost corner, the one toward the viewer
    // (the lower one on screen).
    let next = [(leftmost + 1) % 4, (leftmost + 3) % 4]
        .into_iter()
        .max_by(|&p, &q| corners[p].y.total_cmp(&corners[q].y))
        .unwrap_or(0);
    let middle = point(
        (corners[leftmost].x + corners[next].x) / 2.0,
        (corners[leftmost].y + corners[next].y) / 2.0,
    );
    Some(point(middle.x - 150.0, middle.y + 25.0 - 13.0))
}

/// Places ground `g`'s label clear of every projected 3D block polygon,
/// earlier ground labels, the top headline band, and the bottom-left action
/// button row, even during 3D orbit rotation. Keeps the default
/// [`ground_name_at`] anchor whenever it is already collision-free and inside
/// the safe canvas bounds; otherwise searches cleanly outward along the
/// ground's perimeter.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_ground_name(
    scene: &PartsScene,
    view: &FrameView,
    g: usize,
    width: f32,
    block_hulls: &[BoundedHull],
    other_grounds: &[Bounds<f32>],
    room: (f32, f32),
    bottom_pad: f32,
    headline_exclusion: Option<Bounds<f32>>,
) -> Option<Pt> {
    let preferred = ground_name_at(scene, view, g)?;
    let pad = 5.0_f32;
    let ground_gap = 10.0_f32;
    let top_limit = if headline_exclusion.is_some() {
        EDGE
    } else {
        LINE_TOP + 38.0
    };
    let bottom_limit = (room.1 - bottom_pad - 8.0).max(top_limit + GROUND_NAME_HEIGHT);
    let rect_at = |at: Pt| Bounds {
        origin: at,
        size: size(width, GROUND_NAME_HEIGHT),
    };
    let in_vertical_safe_room = |r: &Bounds<f32>| -> bool {
        r.origin.y >= top_limit && r.origin.y + r.size.height <= bottom_limit
    };
    let in_safe_room = |r: &Bounds<f32>| -> bool {
        r.origin.x >= EDGE && r.origin.x + r.size.width <= room.0 - EDGE && in_vertical_safe_room(r)
    };
    let ground_hulls: Vec<(usize, BoundedHull)> = if features::by_feature(scene) {
        Vec::new()
    } else {
        scene
            .grounds
            .iter()
            .enumerate()
            .map(|(idx, ground)| (idx, BoundedHull::of(box_outline(view, &ground.area))))
            .collect()
    };
    let bridge_hulls: Vec<BoundedHull> = if features::by_feature(scene) {
        Vec::new()
    } else {
        scene
            .bridges
            .iter()
            .map(|bridge| BoundedHull::of(box_outline(view, &bridge.area)))
            .collect()
    };
    // Approximate callout corridors of the "it starts here" note (up-left of
    // the starting block) and the "each bridge ..." note (up-right of the last
    // bridge) so relocated ground labels never collide with either note at any
    // viewport size.
    let mut note_boxes: Vec<Bounds<f32>> = Vec::new();
    if !features::by_feature(scene) {
        if let Some(block) = scene
            .grounds
            .iter()
            .filter(|ground| ground.side == und_core::layout_parts::GroundSide::Sends)
            .flat_map(|ground| ground.slabs.iter())
            .flat_map(|slab| slab.blocks.iter())
            .find(|block| block.starts)
        {
            let a = block.area;
            let anchor = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth / 2.0);
            note_boxes.push(Bounds {
                origin: point(anchor.x - 460.0, anchor.y - 125.0),
                size: size(410.0, 115.0),
            });
        }
        if let Some(last_bridge) = scene.bridges.last() {
            let (bx, by, bz) = bridge_point(last_bridge.area, 0.5);
            let anchor = view.at(bx, by, bz);
            note_boxes.push(Bounds {
                origin: point(anchor.x + 80.0, anchor.y - 135.0),
                size: size(320.0, 90.0),
            });
        }
    }
    let hits_blocks_or_grounds = |r: &Bounds<f32>| -> bool {
        let padded = Bounds {
            origin: point(r.origin.x - pad, r.origin.y - pad),
            size: size(r.size.width + 2.0 * pad, r.size.height + 2.0 * pad),
        };
        let ground_padded = Bounds {
            origin: point(r.origin.x - 8.0, r.origin.y - 8.0),
            size: size(r.size.width + 16.0, r.size.height + 16.0),
        };
        let bridge_padded = Bounds {
            origin: point(r.origin.x - 14.0, r.origin.y - 16.0),
            size: size(r.size.width + 28.0, r.size.height + 32.0),
        };
        block_hulls.iter().any(|h| h.meets_rect(&padded))
            || ground_hulls
                .iter()
                .any(|(_, h)| h.meets_rect(&ground_padded))
            || bridge_hulls.iter().any(|h| h.meets_rect(&bridge_padded))
            || other_grounds.iter().any(|o| overlaps(r, o, ground_gap))
            || note_boxes.iter().any(|nb| overlaps(r, nb, 10.0))
            || headline_exclusion.is_some_and(|hl| overlaps(r, &hl, 8.0))
    };

    let area = if features::by_feature(scene) {
        features::names_side(scene, g)?
    } else {
        scene.grounds.get(g)?.area
    };
    let corners = [
        view.at(area.x, area.y, area.z),
        view.at(area.x + area.width, area.y, area.z),
        view.at(area.x + area.width, area.y, area.z + area.depth),
        view.at(area.x, area.y, area.z + area.depth),
    ];
    let g_min_x = corners.iter().map(|p| p.x).fold(f32::MAX, f32::min);
    let g_max_x = corners.iter().map(|p| p.x).fold(f32::MIN, f32::max);
    let g_min_y = corners.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let g_max_y = corners.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    // If the entire ground has been panned off-screen, hide its label instead
    // of leaving it floating detached in empty space.
    if g_max_x < 0.0 || g_min_x > room.0 || g_max_y < 0.0 || g_min_y > room.1 {
        return None;
    }
    let rect_dist_to_ground = |at: Pt| -> f32 {
        let rx0 = at.x;
        let rx1 = at.x + width;
        let ry0 = at.y;
        let ry1 = at.y + GROUND_NAME_HEIGHT;
        let dx = if rx1 < g_min_x {
            g_min_x - rx1
        } else if rx0 > g_max_x {
            rx0 - g_max_x
        } else {
            0.0
        };
        let dy = if ry1 < g_min_y {
            g_min_y - ry1
        } else if ry0 > g_max_y {
            ry0 - g_max_y
        } else {
            0.0
        };
        dx.hypot(dy)
    };
    let center = point(
        corners.iter().map(|p| p.x).sum::<f32>() * 0.25,
        corners.iter().map(|p| p.y).sum::<f32>() * 0.25,
    );
    let label_belongs_to_own_ground = |at: Pt| -> bool {
        let label_mid = point(at.x + width * 0.5, at.y + GROUND_NAME_HEIGHT * 0.5);
        !ground_hulls
            .iter()
            .filter(|(idx, _)| *idx != g)
            .any(|(_, h)| h.length_inside(label_mid, center) > 2.0)
    };

    // Keep the default anchor when it clears blocks, plates, bridges, other
    // ground labels, callout notes, the headline, and the bottom button row,
    // and visually belongs to ground `g` without crossing another ground
    // (while still allowing user-zoomed labels to pan off left/right edges).
    let pref_rect = rect_at(preferred);
    if in_vertical_safe_room(&pref_rect)
        && !hits_blocks_or_grounds(&pref_rect)
        && label_belongs_to_own_ground(preferred)
    {
        return Some(preferred);
    }

    let is_clear = |at: Pt| -> bool {
        let r = rect_at(at);
        in_safe_room(&r)
            && !hits_blocks_or_grounds(&r)
            && label_belongs_to_own_ground(at)
            && rect_dist_to_ground(at) <= 135.0
    };

    let mut best: Option<(f32, Pt)> = None;
    let mut consider = |at: Pt, bias: f32| {
        if !is_clear(at) {
            return;
        }
        let label_mid = point(at.x + width * 0.5, at.y + GROUND_NAME_HEIGHT * 0.5);
        let own_dist = (label_mid.x - center.x).hypot(label_mid.y - center.y);
        let pref_dist = (at.x - preferred.x).hypot(at.y - preferred.y);
        let nearer_other = ground_hulls
            .iter()
            .filter(|(idx, _)| *idx != g)
            .any(|(_, h)| {
                (label_mid.x - h.center.x).hypot(label_mid.y - h.center.y) + 8.0 < own_dist
            });
        let neighbor_penalty = if nearer_other { 260.0 } else { 0.0 };
        let dist = 0.65 * own_dist + 0.35 * pref_dist + bias + neighbor_penalty;
        if best.is_none_or(|(b, _)| dist < b) {
            best = Some((dist, at));
        }
    };

    // 1. Push outward from preferred away from ground centroid and along
    //    screen directions (clamped in-bounds when preferred started off-edge
    //    or below the bottom action buttons).
    let clamped_pref = point(
        preferred.x.clamp(EDGE, (room.0 - EDGE - width).max(EDGE)),
        preferred.y.clamp(
            top_limit,
            (bottom_limit - GROUND_NAME_HEIGHT).max(top_limit),
        ),
    );
    consider(clamped_pref, 4.0);

    let dir_x = preferred.x + width * 0.5 - center.x;
    let dir_y = preferred.y + GROUND_NAME_HEIGHT * 0.5 - center.y;
    let dir_len = dir_x.hypot(dir_y).max(1.0);
    let (ux, uy) = (dir_x / dir_len, dir_y / dir_len);
    for step in [16.0_f32, 32.0, 48.0, 68.0, 92.0, 120.0, 152.0, 188.0] {
        consider(point(preferred.x + ux * step, preferred.y + uy * step), 0.0);
        consider(point(clamped_pref.x, clamped_pref.y - step), 6.0);
        consider(point(clamped_pref.x, clamped_pref.y + step), 8.0);
        consider(point(clamped_pref.x - step, clamped_pref.y), 10.0);
        consider(point(clamped_pref.x + step, clamped_pref.y), 12.0);
        consider(point(preferred.x, preferred.y - step), 10.0);
        consider(point(preferred.x, preferred.y + step), 12.0);
    }

    // 2. Push outward from every perimeter edge and corner of ground `g`.
    for i in 0..4 {
        let p0 = corners[i];
        let p1 = corners[(i + 1) % 4];
        let ex = p1.x - p0.x;
        let ey = p1.y - p0.y;
        let elen = ex.hypot(ey).max(1.0);
        let mut nx = -ey / elen;
        let mut ny = ex / elen;
        let mid = point((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        if nx * (mid.x - center.x) + ny * (mid.y - center.y) < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        let edge_bias = if mid.y >= center.y { 0.0 } else { 20.0 };
        for frac in [0.25_f32, 0.5, 0.75] {
            let base = point(p0.x + ex * frac, p0.y + ey * frac);
            for dist in [18.0_f32, 34.0, 54.0, 78.0, 106.0, 140.0, 180.0] {
                let px = base.x + nx * dist;
                let py = base.y + ny * dist;
                let ax = if nx < -0.25 {
                    px - width
                } else if nx > 0.25 {
                    px
                } else {
                    px - width * 0.5
                };
                consider(point(ax, py - GROUND_NAME_HEIGHT * 0.5), edge_bias);
                // Also try centered/clamped alignment for wide names near edges.
                let clamped_x = ax.clamp(EDGE, (room.0 - EDGE - width).max(EDGE));
                if (clamped_x - ax).abs() > 1.0 {
                    consider(
                        point(clamped_x, py - GROUND_NAME_HEIGHT * 0.5),
                        edge_bias + 10.0,
                    );
                }
            }
        }
        let cx = p0.x - center.x;
        let cy = p0.y - center.y;
        let clen = cx.hypot(cy).max(1.0);
        let (cnx, cny) = (cx / clen, cy / clen);
        for dist in [22.0_f32, 42.0, 68.0, 98.0, 134.0, 174.0] {
            let px = p0.x + cnx * dist;
            let py = p0.y + cny * dist;
            let ax = if cnx < -0.2 {
                px - width
            } else if cnx > 0.2 {
                px
            } else {
                px - width * 0.5
            };
            consider(point(ax, py - GROUND_NAME_HEIGHT * 0.5), 12.0);
            let clamped_x = ax.clamp(EDGE, (room.0 - EDGE - width).max(EDGE));
            if (clamped_x - ax).abs() > 1.0 {
                consider(point(clamped_x, py - GROUND_NAME_HEIGHT * 0.5), 18.0);
            }
        }
    }

    if let Some((_, at)) = best {
        return Some(at);
    }

    // Last-resort fallback: stay strictly inside the safe canvas bounds (never
    // colliding with the bottom-left buttons or top headline) and step clear
    // of earlier ground labels — but never float detached >135px from the ground.
    let mut fallback = clamped_pref;
    for _ in 0..8 {
        let r = rect_at(fallback);
        let Some(hit) = other_grounds.iter().find(|o| overlaps(&r, o, ground_gap)) else {
            break;
        };
        let up = hit.origin.y - ground_gap - GROUND_NAME_HEIGHT;
        let down = hit.origin.y + hit.size.height + ground_gap;
        if up >= top_limit {
            fallback.y = up;
        } else if down + GROUND_NAME_HEIGHT <= bottom_limit {
            fallback.y = down;
        } else {
            break;
        }
    }
    if rect_dist_to_ground(fallback) > 135.0 {
        return None;
    }
    Some(fallback)
}

/// Separates projected feature labels vertically in screen space so orbited
/// feature names never pile onto each other or overlap the top-left headline
/// safe zone. Updates both the hit boxes and the matching `FeatureName` text
/// drawing ops by the same delta.
pub(crate) fn deoverlap_feature_names(
    boxes: &mut [(usize, Bounds<f32>)],
    ops: &mut [DrawOp],
    headline: Bounds<f32>,
    bottom_limit: f32,
) {
    if boxes.is_empty() {
        return;
    }
    const GAP_Y: f32 = 4.0;
    const PAD_X: f32 = 6.0;
    let headline_bottom = headline.origin.y + headline.size.height + 6.0;
    let headline_right = headline.origin.x + headline.size.width + 6.0;
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        boxes[a]
            .1
            .origin
            .y
            .total_cmp(&boxes[b].1.origin.y)
            .then_with(|| boxes[a].0.cmp(&boxes[b].0))
    });
    let orig_ys: Vec<f32> = boxes.iter().map(|(_, area)| area.origin.y).collect();
    let mut placed: Vec<Bounds<f32>> = Vec::with_capacity(boxes.len());
    for &idx in &order {
        let mut area = boxes[idx].1;
        if area.origin.x < headline_right && area.origin.y < headline_bottom {
            area.origin.y = headline_bottom;
        }
        loop {
            let push_to = placed
                .iter()
                .filter(|prev| {
                    area.origin.x < prev.origin.x + prev.size.width + PAD_X
                        && prev.origin.x < area.origin.x + area.size.width + PAD_X
                        && area.origin.y < prev.origin.y + prev.size.height + GAP_Y
                        && prev.origin.y < area.origin.y + area.size.height + GAP_Y
                })
                .map(|prev| prev.origin.y + prev.size.height + GAP_Y)
                .fold(None, |acc: Option<f32>, y| {
                    Some(acc.map_or(y, |cur| cur.max(y)))
                });
            match push_to {
                Some(next_y) if next_y > area.origin.y + 0.01 => area.origin.y = next_y,
                _ => break,
            }
        }
        boxes[idx].1 = area;
        placed.push(area);
    }
    // If pushing down ran past the bottom margin, gently compact upward from
    // the bottom where room exists above without colliding.
    if let Some(&last_idx) = order.last() {
        let last = boxes[last_idx].1;
        let overflow = last.origin.y + last.size.height - bottom_limit;
        if overflow > 0.0 {
            for pos in (0..order.len()).rev() {
                let idx = order[pos];
                let area = boxes[idx].1;
                let min_y = if area.origin.x < headline_right {
                    headline_bottom
                } else {
                    LINE_TOP
                };
                let floor_above = order[..pos]
                    .iter()
                    .map(|&other_idx| boxes[other_idx].1)
                    .filter(|prev| {
                        area.origin.x < prev.origin.x + prev.size.width + PAD_X
                            && prev.origin.x < area.origin.x + area.size.width + PAD_X
                    })
                    .map(|prev| prev.origin.y + prev.size.height + GAP_Y)
                    .fold(min_y, f32::max);
                let target_y = (area.origin.y - overflow).max(floor_above);
                if target_y < area.origin.y {
                    boxes[idx].1.origin.y = target_y;
                }
            }
        }
    }
    for (idx, &(g, area)) in boxes.iter().enumerate() {
        let dy = area.origin.y - orig_ys[idx];
        if dy.abs() > 1e-4 {
            for op in ops.iter_mut() {
                if let DrawOp::Text {
                    at,
                    what: Thing::FeatureName(ground),
                    ..
                } = op
                {
                    if *ground == g {
                        at.y += dy;
                    }
                }
            }
        }
    }
}
