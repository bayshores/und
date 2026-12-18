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
use crate::canvas::parts_geom::{box_outline, hull_of, overlaps, BoundedHull};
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
        let full = Bounds {
            origin: at,
            size: size(width, 18.0),
        };
        let padded = Bounds {
            origin: point(at.x - 2.0, at.y - 1.0),
            size: size(width + 4.0, 20.0),
        };
        at.x >= sides.0
            && at.x + width <= sides.1
            && !blocks.iter().any(|h| h.meets_rect(&padded))
            && !bridges.iter().any(|h| h.meets_rect(&padded))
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

/// The places along a bridge to try for its tag: `(gap_shares, fallback_shares)`.
/// `gap_shares` stays strictly in the open stretch between grounds (starting at
/// the gap midpoint, then staggered fractions like 0.35/0.65/0.25/0.75 across
/// the gap), while `fallback_shares` holds the remaining positions along the
/// bridge if the open gap is full.
fn tag_shares_split(scene: &PartsScene, bridge: Box3) -> (Vec<f32>, Vec<f32>) {
    let on_no_ground = |share: f32| {
        let (x, _, z) = bridge_point(bridge, share);
        !scene.grounds.iter().any(|ground| {
            let a = ground.area;
            x >= a.x && x <= a.x + a.width && z >= a.z && z <= a.z + a.depth
        })
    };
    let free: Vec<f32> = (0..=40)
        .map(|k| k as f32 / 40.0)
        .filter(|&share| on_no_ground(share))
        .collect();
    let gap = match (free.first(), free.last()) {
        (Some(first), Some(last)) => (first + last) / 2.0,
        _ => 0.5,
    };
    let mut gap_shares: Vec<f32> = Vec::new();
    let push_unique = |list: &mut Vec<f32>, s: f32| {
        if !list.iter().any(|&x| (x - s).abs() < 1e-3) {
            list.push(s);
        }
    };
    if let (Some(&lo), Some(&hi)) = (free.first(), free.last()) {
        let span = hi - lo;
        for frac in [0.5_f32, 0.35, 0.65, 0.25, 0.75, 0.15, 0.85] {
            let s = (lo + span * frac).clamp(0.05, 0.95);
            if on_no_ground(s) {
                push_unique(&mut gap_shares, s);
            }
        }
        let mut rest_gap: Vec<f32> = (2..=38)
            .map(|k| k as f32 / 40.0)
            .filter(|&s| on_no_ground(s))
            .collect();
        rest_gap.sort_by(|a, b| (a - gap).abs().total_cmp(&(b - gap).abs()));
        for s in rest_gap {
            push_unique(&mut gap_shares, s);
        }
    } else {
        push_unique(&mut gap_shares, gap);
    }
    let mut fallback_shares: Vec<f32> = (2..=38)
        .map(|k| k as f32 / 40.0)
        .filter(|&s| !gap_shares.iter().any(|&g| (g - s).abs() < 1e-3))
        .collect();
    fallback_shares.sort_by(|a, b| (a - gap).abs().total_cmp(&(b - gap).abs()));
    (gap_shares, fallback_shares)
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
    let tag_gap = TAG_GAP.max(8.0);
    let name_gap = TAG_NAME_GAP.max(6.0);
    let block_clear = TAG_BLOCK_CLEAR.max(4.0);
    let mut placed: Vec<Option<TagPlace>> = vec![None; scene.bridges.len()];
    let mut kept: Vec<Bounds<f32>> = Vec::new();
    let mut seen_full_tags: Vec<&str> = Vec::new();
    let mut seen_rendered_texts: Vec<String> = Vec::new();
    for &b in order {
        let bridge = &scene.bridges[b];
        let is_lit = lit(b);
        let full_tag = words.tags[b].as_str();
        // Never draw two identical bridge pills for parallel bridges carrying
        // the same symbol/route at rest; hovered/selected/followed bridges are
        // ordered first so the active bridge always wins its label.
        if !is_lit && seen_full_tags.contains(&full_tag) {
            continue;
        }
        let lift = lift_of(b);
        let (gap_shares, fallback_shares) = tag_shares_split(scene, bridge.area);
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
            |mine: &Bounds<f32>| !kept.iter().any(|other| overlaps(mine, other, tag_gap));
        let free_of_names =
            |mine: &Bounds<f32>| !avoid.iter().any(|other| overlaps(mine, other, name_gap));
        let off_blocks = |mine: &Bounds<f32>| {
            let padded = Bounds {
                origin: point(mine.origin.x - block_clear, mine.origin.y - block_clear),
                size: size(
                    mine.size.width + 2.0 * block_clear,
                    mine.size.height + 2.0 * block_clear,
                ),
            };
            !block_hulls.iter().any(|hull| hull.meets_rect(&padded))
        };
        let (ax, ay, az) = bridge_point(bridge.area, 0.2);
        let (bx, by_z, bz) = bridge_point(bridge.area, 0.8);
        let p0 = view.at(ax, ay, az);
        let p1 = view.at(bx, by_z, bz);
        let (bdx, bdy) = (p1.x - p0.x, p1.y - p0.y);
        let blen = bdx.hypot(bdy).max(1.0);
        let (perp_x, perp_y) = (-bdy / blen, bdx / blen);
        let offsets_for = |width: f32| -> Vec<Pt> {
            let row = TAG_HEIGHT + tag_gap;
            if island {
                let side = width / 2.0 + 8.0;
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
                // Keep each tag near its own bridge; stagger vertically and
                // perpendicular to the bridge span when parallel bridges sit
                // close together in screen space.
                vec![
                    point(0.0, 0.0),
                    point(0.0, -12.0),
                    point(0.0, 12.0),
                    point(perp_x * row, perp_y * row),
                    point(-perp_x * row, -perp_y * row),
                    point(0.0, -row),
                    point(0.0, row),
                    point(0.0, -1.5 * row),
                    point(0.0, 1.5 * row),
                ]
            }
        };
        let try_shares = |share_list: &[f32], require_off_blocks: bool| -> Option<TagPlace> {
            for text in &texts {
                // Avoid two distinct bridges shortening to the exact same
                // ambiguous ellipsis text (e.g. two `plot_le…` pills).
                if !is_lit && seen_rendered_texts.iter().any(|prev| prev == text) {
                    continue;
                }
                let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
                let offsets = offsets_for(width);
                for by in &offsets {
                    for &share in share_list {
                        let mine = bounds_for(width, share, *by);
                        if inside(&mine)
                            && free_of_tags(&mine)
                            && free_of_names(&mine)
                            && (!require_off_blocks || off_blocks(&mine))
                        {
                            return Some(TagPlace {
                                bounds: mine,
                                text: text.clone(),
                            });
                        }
                    }
                }
            }
            None
        };
        // First pass: open gap between grounds, strictly off tags, names, and blocks.
        let mut chosen = try_shares(&gap_shares, true);
        // Second pass: remaining bridge span, still strictly off tags, names, and blocks.
        if chosen.is_none() && !fallback_shares.is_empty() {
            chosen = try_shares(&fallback_shares, true);
        }
        // On islands a bridge can be too short to sit completely off its
        // own island's blocks; allow a spot off all tags and names.
        if chosen.is_none() && island {
            chosen = try_shares(&gap_shares, false);
            if chosen.is_none() && !fallback_shares.is_empty() {
                chosen = try_shares(&fallback_shares, false);
            }
        }
        // A hovered, chosen or followed bridge always shows its full tag,
        // searching staggered span positions and perpendicular offsets to
        // stay off other tags, names, and blocks whenever possible.
        if chosen.is_none() && is_lit {
            let text = &words.tags[b];
            let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
            let row = TAG_HEIGHT + tag_gap;
            let mut lit_offsets = offsets_for(width);
            lit_offsets.extend([
                point(0.0, -2.0 * row),
                point(0.0, 2.0 * row),
                point(perp_x * 2.0 * row, perp_y * 2.0 * row),
                point(-perp_x * 2.0 * row, -perp_y * 2.0 * row),
                point(0.0, -2.6 * row),
                point(0.0, 2.6 * row),
            ]);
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
                let tier = if inside(mine)
                    && free_of_tags(mine)
                    && free_of_names(mine)
                    && off_blocks(mine)
                {
                    0
                } else if free_of_tags(mine) && free_of_names(mine) && off_blocks(mine) {
                    1
                } else if inside(mine) && free_of_tags(mine) && free_of_names(mine) {
                    2
                } else if free_of_tags(mine) && free_of_names(mine) {
                    3
                } else if free_of_tags(mine) {
                    4
                } else {
                    5
                };
                let area = overlap_area(mine, &kept) * 4.0 + overlap_area(mine, avoid);
                (tier, area)
            };
            let best = lit_offsets
                .iter()
                .flat_map(|&by| {
                    gap_shares
                        .iter()
                        .chain(fallback_shares.iter())
                        .map(move |&share| bounds_for(width, share, by))
                })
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
            seen_full_tags.push(full_tag);
            seen_rendered_texts.push(place.text.clone());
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
    let pad = 8.0_f32;
    let ground_gap = 12.0_f32;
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
    let bridge_corridor: Option<BoundedHull> = if bridge_hulls.is_empty() {
        None
    } else {
        let pts: Vec<Pt> = bridge_hulls
            .iter()
            .flat_map(|h| h.hull.iter().copied())
            .collect();
        Some(BoundedHull::of(hull_of(pts)))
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
    let center = point(
        corners.iter().map(|p| p.x).sum::<f32>() * 0.25,
        corners.iter().map(|p| p.y).sum::<f32>() * 0.25,
    );
    // Convex hull of ground `g` combined with each other ground captures the
    // exact inter-ground bridge channel at every 3D orbit angle and tilt.
    let pair_hulls: Vec<BoundedHull> = ground_hulls
        .iter()
        .filter(|(idx, _)| *idx != g)
        .map(|(_, other)| {
            let mut pts = Vec::with_capacity(corners.len() + other.hull.len());
            pts.extend_from_slice(&corners);
            pts.extend_from_slice(&other.hull);
            BoundedHull::of(hull_of(pts))
        })
        .collect();
    // Outward unit direction from the overall scene center through ground `g`,
    // so ground labels strongly prefer the clean outer edge away from other
    // grounds and away from the center bridge channel.
    let outward_dir: Option<(f32, f32)> = if ground_hulls.len() >= 2 {
        let inv = 1.0 / ground_hulls.len() as f32;
        let scene_cx = ground_hulls.iter().map(|(_, h)| h.center.x).sum::<f32>() * inv;
        let scene_cy = ground_hulls.iter().map(|(_, h)| h.center.y).sum::<f32>() * inv;
        let dx = center.x - scene_cx;
        let dy = center.y - scene_cy;
        let len = dx.hypot(dy);
        (len > 1.0).then_some((dx / len, dy / len))
    } else {
        None
    };

    let hits_blocks_or_grounds = |r: &Bounds<f32>| -> bool {
        let padded = Bounds {
            origin: point(r.origin.x - pad, r.origin.y - pad),
            size: size(r.size.width + 2.0 * pad, r.size.height + 2.0 * pad),
        };
        let ground_padded = Bounds {
            origin: point(r.origin.x - 10.0, r.origin.y - 10.0),
            size: size(r.size.width + 20.0, r.size.height + 20.0),
        };
        // Extra vertical headroom above bridges keeps ground labels out of
        // the airspace where bridge tags float (TAG_RISE = 26px).
        let bridge_padded = Bounds {
            origin: point(r.origin.x - 16.0, r.origin.y - 14.0),
            size: size(r.size.width + 32.0, r.size.height + 50.0),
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
    let in_inter_ground_channel = |r: &Bounds<f32>| -> bool {
        let ch_pad = Bounds {
            origin: point(r.origin.x - 8.0, r.origin.y - 8.0),
            size: size(r.size.width + 16.0, r.size.height + 16.0),
        };
        if pair_hulls.iter().any(|h| h.meets_rect(&ch_pad)) {
            return true;
        }
        if let Some(corridor) = &bridge_corridor {
            let corr_pad = Bounds {
                origin: point(r.origin.x - 16.0, r.origin.y - 14.0),
                size: size(r.size.width + 32.0, r.size.height + 50.0),
            };
            if corridor.meets_rect(&corr_pad) {
                return true;
            }
        }
        false
    };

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
    let label_belongs_to_own_ground = |at: Pt| -> bool {
        let label_mid = point(at.x + width * 0.5, at.y + GROUND_NAME_HEIGHT * 0.5);
        let own_dist = (label_mid.x - center.x).hypot(label_mid.y - center.y);
        !ground_hulls
            .iter()
            .filter(|(idx, _)| *idx != g)
            .any(|(_, h)| {
                h.length_inside(label_mid, center) > 2.0
                    || (label_mid.x - h.center.x).hypot(label_mid.y - h.center.y) <= own_dist + 12.0
            })
    };
    let on_outer_side = |at: Pt| -> bool {
        let Some((ox, oy)) = outward_dir else {
            return true;
        };
        let label_mid = point(at.x + width * 0.5, at.y + GROUND_NAME_HEIGHT * 0.5);
        let dx = label_mid.x - center.x;
        let dy = label_mid.y - center.y;
        let len = dx.hypot(dy).max(1.0);
        (dx / len) * ox + (dy / len) * oy >= -0.05
    };

    // Keep the default anchor when it sits on the clean outer side (not
    // squeezed inside the inter-ground bridge channel or drifted nearer to
    // another ground) and clears all blocks, plates, bridges, notes, and
    // vertical UI chrome (while still allowing user-zoomed labels to pan
    // naturally off the left/right edges).
    let pref_rect = rect_at(preferred);
    if in_vertical_safe_room(&pref_rect)
        && !hits_blocks_or_grounds(&pref_rect)
        && !in_inter_ground_channel(&pref_rect)
        && label_belongs_to_own_ground(preferred)
        && on_outer_side(preferred)
    {
        return Some(preferred);
    }

    let is_clear = |at: Pt| -> bool {
        let r = rect_at(at);
        in_safe_room(&r)
            && !hits_blocks_or_grounds(&r)
            && !in_inter_ground_channel(&r)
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
        let edge_dist = rect_dist_to_ground(at);
        let nearer_other = ground_hulls
            .iter()
            .filter(|(idx, _)| *idx != g)
            .any(|(_, h)| {
                (label_mid.x - h.center.x).hypot(label_mid.y - h.center.y) + 8.0 < own_dist
            });
        let neighbor_penalty = if nearer_other { 260.0 } else { 0.0 };
        let outward_penalty = if let Some((ox, oy)) = outward_dir {
            let cdx = label_mid.x - center.x;
            let cdy = label_mid.y - center.y;
            let clen = cdx.hypot(cdy).max(1.0);
            let dot = (cdx / clen) * ox + (cdy / clen) * oy;
            (1.0 - dot) * 75.0
        } else {
            0.0
        };
        let dist = 1.0 * edge_dist
            + 0.30 * own_dist
            + 0.15 * pref_dist
            + outward_penalty
            + bias
            + neighbor_penalty;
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

    // 2. Push outward from every perimeter edge and corner of ground `g`,
    //    strongly preferring outer edges facing away from the scene center.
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
        let outward_edge_bonus = outward_dir
            .map(|(ox, oy)| if nx * ox + ny * oy > 0.2 { -18.0 } else { 14.0 })
            .unwrap_or(0.0);
        let edge_bias = (if mid.y >= center.y { 0.0 } else { 14.0 }) + outward_edge_bonus;
        for frac in [0.15_f32, 0.32, 0.5, 0.68, 0.85] {
            let base = point(p0.x + ex * frac, p0.y + ey * frac);
            for dist in [14.0_f32, 24.0, 38.0, 56.0, 78.0, 104.0, 130.0] {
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
        for dist in [18.0_f32, 34.0, 54.0, 78.0, 106.0, 134.0] {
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

    // If deeply zoomed/cropped so every perimeter spot hits a 3D block hull,
    // falls inside the bridge channel, or leaves the viewport, hide cleanly
    // rather than slapping the ground name on top of a 3D block.
    best.map(|(_, at)| at)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::parts_frame::{FrameView, FIRST_CAMERA, TAG_GAP, TAG_NAME_GAP};
    use crate::canvas::parts_geom::{box_outline, hull_of, overlaps, scene_bounded_hulls};
    use crate::canvas::stack::StackCamera;
    use und_core::layout_parts::{
        BlockRef, BlockRole, BlockSize, Box3, GroundSide, PartsBlock, PartsBridge, PartsGround,
        PartsScene, PartsSlab, SlabRef,
    };
    use und_core::parts::PartKind;
    use und_core::requests::CodePlace;

    struct MonoMeasure;
    impl Measure for MonoMeasure {
        fn width(&self, text: &str, size: f32, _weight: FontWeight, _mono: bool) -> f32 {
            text.chars().count() as f32 * size * 0.62
        }
    }

    fn make_block(node: usize, x: f32, z: f32, height: f32, starts: bool) -> PartsBlock {
        PartsBlock {
            node,
            role: BlockRole::Used,
            lines: 40,
            size: BlockSize::Medium,
            starts,
            requests: 1,
            marks: Vec::new(),
            area: Box3 {
                x,
                y: 4.0,
                z,
                width: 180.0,
                height,
                depth: 180.0,
            },
        }
    }

    fn make_bridge(x: f32, path: &str, block_idx: usize) -> PartsBridge {
        PartsBridge {
            method: None,
            path: path.into(),
            from: CodePlace {
                part: 0,
                file: 0,
                function: Some(block_idx + 1),
                line: 1,
            },
            to: CodePlace {
                part: 1,
                file: 10,
                function: Some(block_idx + 11),
                line: 1,
            },
            from_slab: SlabRef { ground: 0, slab: 0 },
            from_block: Some(BlockRef {
                ground: 0,
                slab: 0,
                block: block_idx,
            }),
            to_block: BlockRef {
                ground: 1,
                slab: 0,
                block: block_idx,
            },
            area: Box3 {
                x,
                y: 5.0,
                z: 256.0,
                width: 12.0,
                height: 4.0,
                depth: 198.0,
            },
        }
    }

    fn two_ground_channel_scene() -> (PartsScene, PartsWords) {
        let scene = PartsScene {
            grounds: vec![
                PartsGround {
                    part: 0,
                    kind: PartKind::Notebook,
                    name: "notebook".into(),
                    side: GroundSide::Sends,
                    slabs: vec![PartsSlab {
                        file: 0,
                        row: 0,
                        blocks: vec![
                            make_block(1, 40.0, 460.0, 60.0, true),
                            make_block(2, 340.0, 460.0, 75.0, false),
                            make_block(3, 620.0, 460.0, 55.0, false),
                        ],
                        left_out_functions: 0,
                        drawn: true,
                        side: GroundSide::Sends,
                        area: Box3 {
                            x: 20.0,
                            y: 0.0,
                            z: 450.0,
                            width: 800.0,
                            height: 4.0,
                            depth: 210.0,
                        },
                    }],
                    quiet_files: 0,
                    left_out_functions: 0,
                    feature: None,
                    area: Box3 {
                        x: 0.0,
                        y: -14.0,
                        z: 430.0,
                        width: 844.0,
                        height: 14.0,
                        depth: 290.0,
                    },
                },
                PartsGround {
                    part: 1,
                    kind: PartKind::Code,
                    name: "code".into(),
                    side: GroundSide::Answers,
                    slabs: vec![PartsSlab {
                        file: 10,
                        row: 0,
                        blocks: vec![
                            make_block(11, 100.0, 40.0, 65.0, false),
                            make_block(12, 390.0, 40.0, 70.0, false),
                            make_block(13, 680.0, 40.0, 60.0, false),
                        ],
                        left_out_functions: 0,
                        drawn: true,
                        side: GroundSide::Answers,
                        area: Box3 {
                            x: 88.0,
                            y: 0.0,
                            z: 30.0,
                            width: 820.0,
                            height: 4.0,
                            depth: 210.0,
                        },
                    }],
                    quiet_files: 0,
                    left_out_functions: 0,
                    feature: None,
                    area: Box3 {
                        x: 68.0,
                        y: -14.0,
                        z: 0.0,
                        width: 894.0,
                        height: 14.0,
                        depth: 290.0,
                    },
                },
            ],
            bridges: vec![
                make_bridge(118.0, "lebron_vs_other_stars", 0),
                make_bridge(408.0, "plot_lebron_vs_baseline", 1),
                make_bridge(424.0, "plot_lebron_vs_baseline", 1),
                make_bridge(714.0, "plot_lebron_vs_stars", 2),
            ],
            left_out_bridges: 0,
            other_requests: 0,
            left_out_features: 0,
        };
        let words = PartsWords {
            project: "sample".into(),
            grounds: vec!["notebook".into(), "code".into()],
            kinds: vec![PartKind::Notebook, PartKind::Code],
            files: vec![vec!["analysis.ipynb".into()], vec!["eda_plots.py".into()]],
            file_ids: vec![vec!["analysis.ipynb".into()], vec!["eda_plots.py".into()]],
            blocks: vec![
                vec![vec!["cell_1".into(), "cell_2".into(), "cell_3".into()]],
                vec![vec![
                    "plot_q3".into(),
                    "plot_q4".into(),
                    "find_moves".into(),
                ]],
            ],
            tags: vec![
                "lebron_vs_other_stars".into(),
                "plot_lebron_vs_baseline".into(),
                "plot_lebron_vs_baseline".into(),
                "plot_lebron_vs_stars".into(),
            ],
            start: None,
            warning: None,
        };
        (scene, words)
    }

    #[test]
    fn ground_label_avoids_bridge_channel_and_hides_when_deeply_zoomed() {
        let (scene, words) = two_ground_channel_scene();
        let room = (1280.0_f32, 760.0_f32);
        for tilt in [20.0_f32, 35.264, 52.0] {
            for step in 0..24 {
                let cam = StackCamera {
                    turn: FIRST_CAMERA.turn + step as f32 * 15.0,
                    tilt,
                    ..FIRST_CAMERA
                };
                let view = FrameView::framed_in(&scene, cam, room, false, None, None).unwrap();
                let (block_hulls, bridge_hulls) = scene_bounded_hulls(&scene, &view);
                let g0_hull = box_outline(&view, &scene.grounds[0].area);
                let g1_hull = box_outline(&view, &scene.grounds[1].area);
                let mut pair_pts = g0_hull.clone();
                pair_pts.extend_from_slice(&g1_hull);
                let pair_hull = BoundedHull::of(hull_of(pair_pts));
                let mut placed_rects = Vec::new();
                for (g, name) in words.grounds.iter().enumerate() {
                    let w = MonoMeasure.width(name, 18.0, FontWeight::BOLD, false);
                    let pos = place_ground_name(
                        &scene,
                        &view,
                        g,
                        w,
                        &block_hulls,
                        &placed_rects,
                        room,
                        95.0,
                        None,
                    )
                    .expect("zoom=1.0 orbit keeps ground label visible on outer perimeter");
                    let rect = Bounds {
                        origin: pos,
                        size: size(w, GROUND_NAME_HEIGHT),
                    };
                    assert!(
                        !block_hulls.iter().any(|h| h.meets_rect(&rect)),
                        "tilt={tilt} turn={}: ground `{name}` overlapped a 3D block",
                        cam.turn
                    );
                    assert!(
                        !bridge_hulls.iter().any(|h| h.meets_rect(&rect)),
                        "tilt={tilt} turn={}: ground `{name}` overlapped a bridge",
                        cam.turn
                    );
                    assert!(
                        !pair_hull.meets_rect(&rect),
                        "tilt={tilt} turn={}: ground `{name}` squeezed into inter-ground channel",
                        cam.turn
                    );
                    for prev in &placed_rects {
                        assert!(!overlaps(&rect, prev, 0.0));
                    }
                    placed_rects.push(rect);
                }
            }
        }

        // Deeply zoomed into a ground whose 3D blocks surround the viewport:
        // must never fall back onto a 3D block (returns None if no clear outer spot exists).
        let zoom_cam = StackCamera {
            turn: 225.0,
            zoom: 3.4,
            pan_x: -160.0,
            pan_y: -80.0,
            ..FIRST_CAMERA
        };
        let view =
            FrameView::framed_in(&scene, zoom_cam, (1050.0, 620.0), false, None, None).unwrap();
        let (block_hulls, _) = scene_bounded_hulls(&scene, &view);
        for (g, name) in words.grounds.iter().enumerate() {
            let w = MonoMeasure.width(name, 18.0, FontWeight::BOLD, false);
            if let Some(pos) = place_ground_name(
                &scene,
                &view,
                g,
                w,
                &block_hulls,
                &[],
                (1050.0, 620.0),
                95.0,
                None,
            ) {
                let rect = Bounds {
                    origin: pos,
                    size: size(w, GROUND_NAME_HEIGHT),
                };
                assert!(
                    !block_hulls.iter().any(|h| h.meets_rect(&rect)),
                    "deeply zoomed ground `{name}` must never land on a 3D block"
                );
            }
        }
    }

    #[test]
    fn bridge_tags_deduplicate_parallel_pills_and_keep_strict_separation() {
        let (scene, words) = two_ground_channel_scene();
        let room = (1280.0_f32, 760.0_f32);
        let order: Vec<usize> = (0..scene.bridges.len()).collect();
        for step in 0..12 {
            let cam = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 30.0,
                ..FIRST_CAMERA
            };
            let view = FrameView::framed_in(&scene, cam, room, false, None, None).unwrap();
            let (block_hulls, _) = scene_bounded_hulls(&scene, &view);
            let avoid = rest_block_names(&scene, &view, &words, &MonoMeasure);
            let placed = place_tags(
                &scene,
                &view,
                &words,
                &avoid,
                Some((24.0, room.0 - 24.0)),
                &order,
                |_| false,
                |_| 0.0,
                &block_hulls,
                &MonoMeasure,
            );
            let shown: Vec<(usize, &TagPlace)> = placed
                .iter()
                .enumerate()
                .filter_map(|(b, p)| p.as_ref().map(|tp| (b, tp)))
                .collect();
            let mut texts = std::collections::HashSet::new();
            for (i, (b1, tp1)) in shown.iter().enumerate() {
                assert!(
                    texts.insert(tp1.text.clone()),
                    "turn={}: duplicate bridge tag text `{}` on bridge {b1}",
                    cam.turn,
                    tp1.text
                );
                for (b2, tp2) in &shown[i + 1..] {
                    assert!(
                        !overlaps(&tp1.bounds, &tp2.bounds, TAG_GAP),
                        "turn={}: bridge {b1} and {b2} tags overlap/crowd",
                        cam.turn
                    );
                }
                for name_rect in &avoid {
                    assert!(
                        !overlaps(&tp1.bounds, name_rect, TAG_NAME_GAP),
                        "turn={}: bridge {b1} tag covers a block name",
                        cam.turn
                    );
                }
                assert!(
                    !block_hulls.iter().any(|h| h.meets_rect(&tp1.bounds)),
                    "turn={}: bridge {b1} tag covers a 3D block hull",
                    cam.turn
                );
            }
            // Bridges 1 and 2 carry the identical route `plot_lebron_vs_baseline`:
            // at most one of them shows a pill at rest.
            assert!(
                !(placed[1].is_some() && placed[2].is_some()),
                "turn={}: parallel duplicate bridges must not both draw pills",
                cam.turn
            );
        }

        // Selecting the second duplicate bridge (index 2) orders it first,
        // shows its full name, and suppresses bridge 1 so text is never duplicated.
        let view = FrameView::framed_in(&scene, FIRST_CAMERA, room, false, None, None).unwrap();
        let (block_hulls, _) = scene_bounded_hulls(&scene, &view);
        let avoid = rest_block_names(&scene, &view, &words, &MonoMeasure);
        let sel_order = vec![2, 0, 1, 3];
        let placed = place_tags(
            &scene,
            &view,
            &words,
            &avoid,
            Some((24.0, room.0 - 24.0)),
            &sel_order,
            |b| b == 2,
            |b| if b == 2 { 4.0 } else { 0.0 },
            &block_hulls,
            &MonoMeasure,
        );
        assert_eq!(
            placed[2].as_ref().map(|p| p.text.as_str()),
            Some("plot_lebron_vs_baseline")
        );
        assert!(
            placed[1].is_none(),
            "non-lit duplicate bridge 1 should be suppressed while bridge 2 is lit"
        );
    }

    #[test]
    fn file_name_place_checks_full_18px_box_against_3d_block_hulls() {
        let corners = [
            point(200.0, 200.0),
            point(240.0, 190.0),
            point(280.0, 200.0),
            point(240.0, 210.0),
        ];
        let width = 100.0;
        // Default spot for corner 0 is origin (150.0, 205.0), full box y in [205..223].
        // Put a block hull touching only the top 2px of that full box (y in [190..207]) —
        // the old shrunken 12px check (`at.y + 3.0 = 208.0`) missed this completely!
        let grazing_block = BoundedHull::of(vec![
            point(140.0, 190.0),
            point(260.0, 190.0),
            point(260.0, 207.0),
            point(140.0, 207.0),
        ]);
        let placed = file_name_place(
            &corners,
            width,
            std::slice::from_ref(&grazing_block),
            &[],
            (24.0, 800.0),
        )
        .expect("finds another clear corner");
        let full = Bounds {
            origin: placed,
            size: size(width, 18.0),
        };
        assert!(
            !grazing_block.meets_rect(&full),
            "full 18px file label box must stay clear of 3D block hull"
        );
    }
}
