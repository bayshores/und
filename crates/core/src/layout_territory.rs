//! Pure deterministic 4-Shelf Territory layout and zero-crossing orthogonal
//! parallel bus router.
//!
//! Organizes the files of a project district into 4 scannable shelves
//! (`Starts & Shell`, `Screens`, `Shared Pieces`, `Data & Helpers`), falling
//! back cleanly to expandable folder/group rows when a view exceeds 20 files.
//! When a file is selected, active incoming (`UsedBy`) and outgoing (`Uses`)
//! links route strictly through central and outer shelf gutters with lane
//! sorting so zero lines cross or touch card text.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::model::EdgeKind;
use crate::plain::plain_role_for_file_with_override;
use crate::view::{GraphIndex, View, ViewNode};

/// Maximum flat file cards before falling back to expandable folder/group rows.
pub const TERRITORY_GROUP_LIMIT: usize = 20;

const CARD_W: f32 = 240.0;
const CARD_H: f32 = 44.0;
const CARD_GAP_Y: f32 = 10.0;
const SHELF_PAD_X: f32 = 14.0;
const SHELF_HEADER_H: f32 = 34.0;
const SHELF_PAD_BOTTOM: f32 = 14.0;
const SHELF_W: f32 = CARD_W + 2.0 * SHELF_PAD_X;
const SHELF_GAP_Y: f32 = 24.0;
const MARGIN_Y: f32 = 28.0;
const OUTER_GUTTER_BASE: f32 = 36.0;
const CENTER_GUTTER_BASE: f32 = 84.0;
const LANE_SPACING: f32 = 10.0;
const GUTTER_CLEARANCE: f32 = 16.0;

/// The 4 shelves of a Territory district, which are also the 4 floors
/// of the Stack. Which one a file is on is decided by `shelf_from_facts`,
/// from links read from the code. `means` says the rule in plain words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelfKind {
    StartsAndShell,
    Screens,
    SharedPieces,
    DataAndHelpers,
}

impl ShelfKind {
    pub fn title(self) -> &'static str {
        match self {
            ShelfKind::StartsAndShell => "Starts & Shell",
            ShelfKind::Screens => "Screens",
            ShelfKind::SharedPieces => "Shared Pieces",
            ShelfKind::DataAndHelpers => "Data & Helpers",
        }
    }

    /// What puts a file on this shelf, in plain words. It is a fact read
    /// from the code, the same one `shelf_from_facts` checks.
    pub fn means(self) -> &'static str {
        match self {
            ShelfKind::StartsAndShell => "The program starts here, or it is not code",
            ShelfKind::Screens => "Shows other files, and no file but a start shows it",
            ShelfKind::SharedPieces => "Shown by a file, or used by several and uses others",
            ShelfKind::DataAndHelpers => "All other code",
        }
    }

    /// Column index in the 2-column architectural layout:
    /// Left column (0): Starts & Shell, Shared Pieces.
    /// Right column (1): Screens, Data & Helpers.
    fn column(self) -> usize {
        match self {
            ShelfKind::StartsAndShell | ShelfKind::SharedPieces => 0,
            ShelfKind::Screens | ShelfKind::DataAndHelpers => 1,
        }
    }
}

/// Direction of an illuminated bus fiber relative to the selected card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BusKind {
    /// Incoming: `from` uses the selected file (`to`).
    UsedBy,
    /// Outgoing: the selected file (`from`) uses `to`.
    Uses,
}

/// One card placed on a shelf of the Territory canvas.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TerritoryCard {
    pub id: String,
    pub plain_label: String,
    pub file_label: String,
    pub icon_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc: Option<u32>,
    pub weight: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opens: Option<String>,
    pub starts: bool,
    pub selected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connected: Option<BusKind>,
    pub shelf: ShelfKind,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One semantic shelf holding a vertical stack of cards.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TerritoryShelf {
    pub kind: ShelfKind,
    pub title: &'static str,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub cards: Vec<TerritoryCard>,
}

/// One orthogonal parallel bus fiber between two cards.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BusRoute {
    pub from: String,
    pub to: String,
    pub kind: BusKind,
    pub points: Vec<(f32, f32)>,
}

/// Complete deterministic Territory scene ready to draw in GPUI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TerritoryScene {
    pub view_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub clustered: bool,
    pub width: f32,
    pub height: f32,
    pub shelves: Vec<TerritoryShelf>,
    pub routes: Vec<BusRoute>,
}

/// Intermediate card before final world coordinates are assigned.
struct PendingCard {
    id: String,
    plain_label: String,
    file_label: String,
    icon_kind: String,
    loc: Option<u32>,
    weight: usize,
    opens: Option<String>,
    starts: bool,
    shelf: ShelfKind,
}

/// Active link between the selected card and a peer card in this scene.
#[derive(Clone)]
struct ActiveLink {
    peer_id: String,
    kind: BusKind,
}

/// Build the deterministic 4-Shelf Territory scene for `view_id`.
///
/// When `selected_id` names a card in this view, active incoming (`UsedBy`)
/// and outgoing (`Uses`) fibers are routed cleanly through the gutters with
/// zero crossings.
pub fn build_territory(
    index: &GraphIndex,
    view_id: &str,
    selected_id: Option<&str>,
) -> Option<TerritoryScene> {
    let view = index.view(view_id)?;
    Some(build_from_view(index, &view, selected_id))
}

/// Build an unclustered Territory scene for an active Quiz question so the
/// subject file and all 4 candidate choice files are ALWAYS visible and
/// directly clickable on their semantic shelves (never hidden inside clusters).
pub fn build_territory_for_quiz(
    index: &GraphIndex,
    view_id: &str,
    subject_id: Option<&str>,
    choice_ids: &[String],
) -> Option<TerritoryScene> {
    let view = index.view(view_id);
    let (in_renders, out_renders) = render_degrees(index);

    let mut ordered_ids: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    if let Some(sub) = subject_id {
        if index.node_index(sub).is_some() && seen.insert(sub.to_string()) {
            ordered_ids.push(sub.to_string());
        }
    }
    for cid in choice_ids {
        if index.node_index(cid).is_some() && seen.insert(cid.clone()) {
            ordered_ids.push(cid.clone());
        }
    }

    // Add a few sibling file nodes from the active view for gentle visual context
    // without crowding the 4 highlighted candidate choices.
    if let Some(ref v) = view {
        for vnode in &v.nodes {
            if ordered_ids.len() >= 9 {
                break;
            }
            if vnode.kind == "file"
                && index.node_index(&vnode.id).is_some()
                && seen.insert(vnode.id.clone())
            {
                ordered_ids.push(vnode.id.clone());
            }
        }
    }

    if ordered_ids.is_empty() {
        return view.map(|v| build_from_view(index, &v, None));
    }

    let entry_ids: BTreeSet<String> = index.overview().starts.into_iter().map(|s| s.id).collect();
    let (used_by, uses) = index.file_links();
    // How many other files of the project a file is linked with, tests
    // left out.
    let linked = |links: &BTreeMap<usize, BTreeSet<usize>>, file: usize| {
        links.get(&file).map_or(0, |all| {
            all.iter().filter(|&&other| !index.is_test(other)).count()
        })
    };
    let pending_cards: Vec<PendingCard> = ordered_ids
        .iter()
        .filter_map(|id| {
            let idx = index.node_index(id)?;
            let node = &index.nodes()[idx];
            let plain_label = plain_role_for_file_with_override(node, None);
            let file_label = node
                .path
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or(&node.name)
                .to_string();
            let icon_kind = icon_for_node(node);
            let starts = entry_ids.contains(&node.id);
            let shelf = shelf_of_file(
                index,
                idx,
                starts,
                &in_renders,
                &out_renders,
                linked(&used_by, idx),
                linked(&uses, idx),
            );
            Some(PendingCard {
                id: node.id.clone(),
                plain_label,
                file_label,
                icon_kind,
                loc: node.loc,
                weight: 1,
                opens: None,
                starts,
                shelf,
            })
        })
        .collect();

    let title = view
        .as_ref()
        .map(|v| humanize_group_label(&v.title))
        .unwrap_or_else(|| "Quiz Map".to_string());
    let description = view.as_ref().and_then(|v| v.description.clone());

    Some(layout_pending_cards(
        view_id.to_string(),
        title,
        description,
        pending_cards,
        false,
        Vec::new(),
        None,
    ))
}

fn build_from_view(index: &GraphIndex, view: &View, selected_id: Option<&str>) -> TerritoryScene {
    // Render degree signals per file node for shelf classification.
    let (in_renders, out_renders) = render_degrees(index);

    // Check if the view already clustered > 20 files via view/groups.rs, or if
    // an isolated flat folder with > 20 files needs deterministic chunk fallback.
    let already_clustered = view
        .nodes
        .iter()
        .any(|n| n.kind == "folder" || n.kind == "group");
    let (pending_cards, clustered, card_edges) =
        if !already_clustered && view.nodes.len() > TERRITORY_GROUP_LIMIT {
            cluster_flat_overflow(index, view)
        } else {
            let cards: Vec<PendingCard> = view
                .nodes
                .iter()
                .map(|vnode| pending_card_from_view_node(index, vnode, &in_renders, &out_renders))
                .collect();
            let edges = extract_view_links(view);
            (cards, already_clustered, edges)
        };

    layout_pending_cards(
        view.id.clone(),
        humanize_group_label(&view.title),
        view.description.clone(),
        pending_cards,
        clustered,
        card_edges,
        selected_id,
    )
}

fn layout_pending_cards(
    view_id: String,
    title: String,
    description: Option<String>,
    pending_cards: Vec<PendingCard>,
    clustered: bool,
    card_edges: Vec<(String, String)>,
    selected_id: Option<&str>,
) -> TerritoryScene {
    // Group cards into the 4 semantic shelves, sorted stably within each shelf.
    let mut by_shelf: BTreeMap<ShelfKind, Vec<PendingCard>> = BTreeMap::new();
    for card in pending_cards {
        by_shelf.entry(card.shelf).or_default().push(card);
    }
    for cards in by_shelf.values_mut() {
        cards.sort_by(|a, b| {
            b.starts
                .cmp(&a.starts)
                .then_with(|| a.plain_label.cmp(&b.plain_label))
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    // Collect active links for the selected card (if present in this scene).
    let selected_key = selected_id.filter(|id| {
        by_shelf
            .values()
            .any(|cards| cards.iter().any(|c| c.id == **id))
    });
    let mut active_links: Vec<ActiveLink> = Vec::new();
    if let Some(sel) = selected_key {
        let mut seen: BTreeSet<(String, BusKind)> = BTreeSet::new();
        for (src, dst) in &card_edges {
            if src == sel && dst != sel && seen.insert((dst.clone(), BusKind::Uses)) {
                active_links.push(ActiveLink {
                    peer_id: dst.clone(),
                    kind: BusKind::Uses,
                });
            }
            if dst == sel && src != sel && seen.insert((src.clone(), BusKind::UsedBy)) {
                active_links.push(ActiveLink {
                    peer_id: src.clone(),
                    kind: BusKind::UsedBy,
                });
            }
        }
    }

    // Determine column membership of each card so gutter widths can be sized
    // cleanly before laying out world coordinates.
    let mut col_of: HashMap<String, usize> = HashMap::new();
    for (&shelf_kind, cards) in &by_shelf {
        let col = shelf_kind.column();
        for card in cards {
            col_of.insert(card.id.clone(), col);
        }
    }

    let mut left_outer_count = 0usize;
    let mut right_outer_count = 0usize;
    let mut center_count = 0usize;
    if let Some(sel) = selected_key {
        let sel_col = col_of[sel];
        for link in &active_links {
            if let Some(&peer_col) = col_of.get(&link.peer_id) {
                if peer_col == sel_col {
                    if sel_col == 0 {
                        left_outer_count += 1;
                    } else {
                        right_outer_count += 1;
                    }
                } else {
                    center_count += 1;
                }
            }
        }
    }

    let left_gutter_w = OUTER_GUTTER_BASE + left_outer_count as f32 * LANE_SPACING;
    let right_gutter_w = OUTER_GUTTER_BASE + right_outer_count as f32 * LANE_SPACING;
    let center_gutter_w = CENTER_GUTTER_BASE + center_count as f32 * LANE_SPACING;

    let has_left = by_shelf.contains_key(&ShelfKind::StartsAndShell)
        || by_shelf.contains_key(&ShelfKind::SharedPieces);
    let has_right = by_shelf.contains_key(&ShelfKind::Screens)
        || by_shelf.contains_key(&ShelfKind::DataAndHelpers);

    let left_col_x = left_gutter_w;
    let right_col_x = if has_left {
        left_col_x + SHELF_W + center_gutter_w
    } else {
        left_gutter_w
    };

    // Map peer -> connected BusKind for visual state on cards.
    let mut connected_map: HashMap<String, BusKind> = HashMap::new();
    for link in &active_links {
        connected_map
            .entry(link.peer_id.clone())
            .or_insert(link.kind);
    }

    // Build shelf rectangles and place cards inside them.
    let mut shelves: Vec<TerritoryShelf> = Vec::new();
    let mut col_y = [MARGIN_Y, MARGIN_Y];

    let shelf_order = [
        ShelfKind::StartsAndShell,
        ShelfKind::SharedPieces,
        ShelfKind::Screens,
        ShelfKind::DataAndHelpers,
    ];
    for kind in shelf_order {
        let Some(pending) = by_shelf.remove(&kind) else {
            continue;
        };
        if pending.is_empty() {
            continue;
        }
        let col = kind.column();
        let shelf_x = if col == 0 { left_col_x } else { right_col_x };
        let shelf_y = col_y[col];
        let count = pending.len();
        let cards_h = count as f32 * CARD_H + count.saturating_sub(1) as f32 * CARD_GAP_Y;
        let shelf_h = SHELF_HEADER_H + cards_h + SHELF_PAD_BOTTOM;

        let mut cards = Vec::with_capacity(count);
        for (idx, p) in pending.into_iter().enumerate() {
            let card_x = shelf_x + SHELF_PAD_X;
            let card_y = shelf_y + SHELF_HEADER_H + idx as f32 * (CARD_H + CARD_GAP_Y);
            let selected = selected_key == Some(p.id.as_str());
            let connected = connected_map.get(&p.id).copied();
            cards.push(TerritoryCard {
                id: p.id,
                plain_label: p.plain_label,
                file_label: p.file_label,
                icon_kind: p.icon_kind,
                loc: p.loc,
                weight: p.weight,
                opens: p.opens,
                starts: p.starts,
                selected,
                connected,
                shelf: kind,
                x: card_x,
                y: card_y,
                width: CARD_W,
                height: CARD_H,
            });
        }

        shelves.push(TerritoryShelf {
            kind,
            title: kind.title(),
            x: shelf_x,
            y: shelf_y,
            width: SHELF_W,
            height: shelf_h,
            cards,
        });
        col_y[col] = shelf_y + shelf_h + SHELF_GAP_Y;
    }

    // Reorder shelves into canonical semantic order for stable JSON output.
    shelves.sort_by_key(|s| s.kind);

    let width = if has_right {
        right_col_x + SHELF_W + right_gutter_w
    } else if has_left {
        left_col_x + SHELF_W + right_gutter_w
    } else {
        left_gutter_w + SHELF_W + right_gutter_w
    };
    let max_bottom = col_y[0]
        .max(col_y[1])
        .saturating_sub_f32(SHELF_GAP_Y)
        .max(MARGIN_Y);
    let height = max_bottom + MARGIN_Y;

    // Route active zero-crossing orthogonal bus fibers for the selected card.
    let routes = match selected_key {
        Some(sel) => route_active_buses(sel, &active_links, &shelves, left_col_x, right_col_x),
        None => Vec::new(),
    };

    TerritoryScene {
        view_id,
        title,
        description,
        clustered,
        width,
        height,
        shelves,
        routes,
    }
}

trait SaturatingSubF32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32;
}

impl SaturatingSubF32 for f32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32 {
        (self - rhs).max(0.0)
    }
}

/// For each file: how many other files show a part of it on screen, and
/// how many it shows a part of (`EdgeKind::Renders`).
///
/// A file where the program starts is not counted among those that show
/// a file: `main.tsx` puts `<App />` on the page, and that does not make
/// the top screen of the program a piece of another screen.
pub(crate) fn render_degrees(index: &GraphIndex) -> (HashMap<usize, usize>, HashMap<usize, usize>) {
    let starts: BTreeSet<usize> = index.program_entry_files().into_iter().collect();
    let mut in_deg: HashMap<usize, usize> = HashMap::new();
    let mut out_deg: HashMap<usize, usize> = HashMap::new();
    let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind != EdgeKind::Renders {
            continue;
        }
        let (Some(sf), Some(df)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if sf != df && seen.insert((sf, df)) {
            *out_deg.entry(sf).or_insert(0) += 1;
            if !starts.contains(&sf) {
                *in_deg.entry(df).or_insert(0) += 1;
            }
        }
    }
    (in_deg, out_deg)
}

fn pending_card_from_view_node(
    index: &GraphIndex,
    vnode: &ViewNode,
    in_renders: &HashMap<usize, usize>,
    out_renders: &HashMap<usize, usize>,
) -> PendingCard {
    let graph_idx = index.node_index(&vnode.id);
    let (plain_label, loc, icon_kind) = if let Some(idx) = graph_idx {
        let node = &index.nodes()[idx];
        let ai_override = vnode.named_by_ai.then_some(vnode.label.as_str());
        let plain = plain_role_for_file_with_override(node, ai_override);
        let icon = icon_for_node(node);
        (plain, node.loc, icon)
    } else {
        let plain = if vnode.named_by_ai {
            vnode.label.clone()
        } else {
            humanize_group_label(vnode.label.trim_end_matches('/'))
        };
        let icon = vnode.subkind.clone().unwrap_or_else(|| vnode.kind.clone());
        (
            if plain.is_empty() {
                vnode.label.clone()
            } else {
                plain
            },
            None,
            icon,
        )
    };

    let shelf = classify_shelf(vnode, graph_idx, in_renders, out_renders);

    PendingCard {
        id: vnode.id.clone(),
        plain_label,
        file_label: vnode.label.clone(),
        icon_kind,
        loc,
        weight: vnode.weight,
        opens: if matches!(vnode.kind.as_str(), "folder" | "group" | "layer") {
            vnode.opens.clone()
        } else {
            None
        },
        starts: vnode.starts,
        shelf,
    }
}

fn icon_for_node(node: &crate::model::Node) -> String {
    let lower = node.name.to_ascii_lowercase();
    if lower.ends_with(".tsx") || lower.ends_with(".jsx") {
        return "react".to_string();
    }
    if lower.starts_with("vite.config.") {
        return "vite".to_string();
    }
    if let Some(sub) = &node.subkind {
        return sub.clone();
    }
    node.kind.as_str().to_string()
}

fn classify_shelf(
    vnode: &ViewNode,
    graph_idx: Option<usize>,
    in_renders: &HashMap<usize, usize>,
    out_renders: &HashMap<usize, usize>,
) -> ShelfKind {
    let shown =
        |by: &HashMap<usize, usize>| graph_idx.and_then(|idx| by.get(&idx).copied()).unwrap_or(0);
    shelf_from_facts(ShelfFacts {
        starts: vnode.starts,
        not_code: not_code(vnode.kind.as_str(), vnode.subkind.as_deref()),
        shown_by: shown(in_renders),
        shows: shown(out_renders),
        used_by: vnode.used_by,
        uses: vnode.uses,
    })
}

/// The shelf (the job group) of one file of the graph. `starts` says
/// whether the program starts in it. `used_by` and `uses` count the
/// other files of the project it is linked with, tests left out.
pub(crate) fn shelf_of_file(
    index: &GraphIndex,
    file: usize,
    starts: bool,
    in_renders: &HashMap<usize, usize>,
    out_renders: &HashMap<usize, usize>,
    used_by: usize,
    uses: usize,
) -> ShelfKind {
    let node = &index.nodes()[file];
    shelf_from_facts(ShelfFacts {
        starts,
        not_code: not_code(node.kind.as_str(), node.subkind.as_deref()),
        shown_by: in_renders.get(&file).copied().unwrap_or(0),
        shows: out_renders.get(&file).copied().unwrap_or(0),
        used_by,
        uses,
    })
}

/// `true` for a file that is not program code: a document, a file of
/// settings, a page (HTML) or a style sheet (CSS).
fn not_code(kind: &str, subkind: Option<&str>) -> bool {
    matches!(kind, "document" | "config") || matches!(subkind, Some("html" | "css"))
}

/// What was read from the code about one file, as far as its shelf
/// needs it.
#[derive(Debug, Clone, Copy, Default)]
struct ShelfFacts {
    /// The program starts in it.
    starts: bool,
    /// It is not program code.
    not_code: bool,
    /// How many other files show a part of it on screen, the files
    /// where the program starts left out.
    shown_by: usize,
    /// How many other files it shows a part of.
    shows: usize,
    /// How many other files use it.
    used_by: usize,
    /// How many other files it uses.
    uses: usize,
}

/// The shelf of a file, from what was read from the code and nothing
/// else. The name of a file and of its folder plays no part: a name is
/// a hint a person gave, not a fact, and a shelf picked from names was
/// wrong for half the files of a web app (issue #46). Each rule here is
/// said in plain words by `ShelfKind::means`. The first one that holds
/// decides.
fn shelf_from_facts(facts: ShelfFacts) -> ShelfKind {
    if facts.starts || facts.not_code {
        ShelfKind::StartsAndShell
    } else if facts.shown_by > 0 {
        ShelfKind::SharedPieces
    } else if facts.shows > 0 {
        ShelfKind::Screens
    } else if facts.used_by >= 2 && facts.uses > 0 {
        ShelfKind::SharedPieces
    } else {
        ShelfKind::DataAndHelpers
    }
}

/// Extract directed links `(src_id, dst_id)` from `View::edges` (expanding
/// bidirectional edges into both directions).
fn extract_view_links(view: &View) -> Vec<(String, String)> {
    let mut links = Vec::new();
    for edge in &view.edges {
        if edge.count > 0 {
            links.push((edge.src.clone(), edge.dst.clone()));
        }
        if edge.back_count > 0 {
            links.push((edge.dst.clone(), edge.src.clone()));
        }
    }
    links
}

/// Fallback when a flat view has > 20 files that `view/groups.rs` kept flat
/// (for example 30 unconnected files in a single folder): fold them cleanly
/// into expandable folder or alphabetical cluster rows.
fn cluster_flat_overflow(
    index: &GraphIndex,
    view: &View,
) -> (Vec<PendingCard>, bool, Vec<(String, String)>) {
    // Group by immediate sub-folder if present, else by chunks of 10 sorted files.
    let mut by_folder: BTreeMap<String, Vec<&ViewNode>> = BTreeMap::new();
    for node in &view.nodes {
        let key = node
            .label
            .split_once('/')
            .map(|(dir, _)| format!("{dir}/"))
            .unwrap_or_default();
        by_folder.entry(key).or_default().push(node);
    }

    let mut cards: Vec<PendingCard> = Vec::new();
    let mut member_to_card: HashMap<&str, String> = HashMap::new();

    if by_folder.len() > 1 {
        for (folder, members) in by_folder {
            let (id, label, plain, opens) = if folder.is_empty() {
                (
                    format!("cluster:{}|root", view.id),
                    format!("{} top-level files", members.len()),
                    "Top-Level Files".to_string(),
                    Some(view.id.clone()),
                )
            } else {
                let open_id = if let Some(rest) = view.id.strip_prefix("layer:") {
                    let (layer_id, base) = rest.split_once('|').unwrap_or((rest, ""));
                    format!("layer:{layer_id}|{base}{folder}")
                } else {
                    view.id.clone()
                };
                (
                    open_id.clone(),
                    folder.clone(),
                    crate::plain::humanize_words(folder.trim_end_matches('/')),
                    Some(open_id),
                )
            };
            let starts = members.iter().any(|m| m.starts);
            let total_loc: u32 = members
                .iter()
                .filter_map(|m| index.node_index(&m.id).and_then(|i| index.nodes()[i].loc))
                .sum();
            for m in &members {
                member_to_card.insert(m.id.as_str(), id.clone());
            }
            cards.push(PendingCard {
                id,
                plain_label: plain,
                file_label: label,
                icon_kind: "folder".to_string(),
                loc: (total_loc > 0).then_some(total_loc),
                weight: members.len(),
                opens,
                starts,
                shelf: if starts {
                    ShelfKind::StartsAndShell
                } else {
                    ShelfKind::SharedPieces
                },
            });
        }
    } else {
        let mut sorted: Vec<&ViewNode> = view.nodes.iter().collect();
        sorted.sort_by(|a, b| a.label.cmp(&b.label));
        let chunk_size = sorted.len().div_ceil(10).max(5);
        for (idx, chunk) in sorted.chunks(chunk_size).enumerate() {
            let first = &chunk[0].label;
            let last = &chunk[chunk.len() - 1].label;
            let id = format!("cluster:{}|{idx}", view.id);
            let starts = chunk.iter().any(|m| m.starts);
            let total_loc: u32 = chunk
                .iter()
                .filter_map(|m| index.node_index(&m.id).and_then(|i| index.nodes()[i].loc))
                .sum();
            for m in chunk {
                member_to_card.insert(m.id.as_str(), id.clone());
            }
            cards.push(PendingCard {
                id,
                plain_label: format!("{first} to {last}"),
                file_label: format!("{} files ({first} to {last})", chunk.len()),
                icon_kind: "group".to_string(),
                loc: (total_loc > 0).then_some(total_loc),
                weight: chunk.len(),
                opens: Some(view.id.clone()),
                starts,
                shelf: if starts {
                    ShelfKind::StartsAndShell
                } else {
                    ShelfKind::DataAndHelpers
                },
            });
        }
    }

    let mut edges = Vec::new();
    for (src, dst) in extract_view_links(view) {
        if let (Some(a), Some(b)) = (
            member_to_card.get(src.as_str()),
            member_to_card.get(dst.as_str()),
        ) {
            if a != b {
                edges.push((a.clone(), b.clone()));
            }
        }
    }
    (cards, true, edges)
}

// ---------------------------------------------------------------------------
// Zero-Crossing Orthogonal Parallel Bus Router
// ---------------------------------------------------------------------------

struct RouteRequest {
    peer_id: String,
    kind: BusKind,
    target_y: f32,
    target_x_left: f32,
    target_x_right: f32,
}

fn route_active_buses(
    selected_id: &str,
    active_links: &[ActiveLink],
    shelves: &[TerritoryShelf],
    left_col_x: f32,
    right_col_x: f32,
) -> Vec<BusRoute> {
    if active_links.is_empty() {
        return Vec::new();
    }

    let mut cards_by_id: HashMap<&str, &TerritoryCard> = HashMap::new();
    for shelf in shelves {
        for card in &shelf.cards {
            cards_by_id.insert(card.id.as_str(), card);
        }
    }
    let Some(sel) = cards_by_id.get(selected_id).copied() else {
        return Vec::new();
    };
    let sel_col = sel.shelf.column();
    let sel_cy = sel.y + sel.height * 0.5;

    // Detect bidirectional pairs so incoming and outgoing fibers attach at
    // cleanly separated parallel ports on the peer card.
    let mut peer_kinds: HashMap<&str, u8> = HashMap::new();
    for link in active_links {
        *peer_kinds.entry(link.peer_id.as_str()).or_insert(0) += 1;
    }

    let mut center_reqs: Vec<RouteRequest> = Vec::new();
    let mut outer_reqs: Vec<RouteRequest> = Vec::new();
    for link in active_links {
        let Some(peer) = cards_by_id.get(link.peer_id.as_str()).copied() else {
            continue;
        };
        let dual = peer_kinds.get(peer.id.as_str()).copied().unwrap_or(0) > 1;
        let offset = if dual {
            match link.kind {
                BusKind::UsedBy => -5.0,
                BusKind::Uses => 5.0,
            }
        } else {
            0.0
        };
        let req = RouteRequest {
            peer_id: peer.id.clone(),
            kind: link.kind,
            target_y: peer.y + peer.height * 0.5 + offset,
            target_x_left: peer.x,
            target_x_right: peer.x + peer.width,
        };
        if peer.shelf.column() == sel_col {
            outer_reqs.push(req);
        } else {
            center_reqs.push(req);
        }
    }

    let mut routes = Vec::with_capacity(center_reqs.len() + outer_reqs.len());

    // 1. Route cross-column links through the central vertical gutter.
    if !center_reqs.is_empty() {
        let gutter_left = left_col_x + SHELF_W;
        let gutter_right = right_col_x;
        route_center_gutter(
            sel,
            sel_col,
            sel_cy,
            gutter_left,
            gutter_right,
            center_reqs,
            &mut routes,
        );
    }

    // 2. Route same-column links through that column's outer gutter.
    if !outer_reqs.is_empty() {
        let outer_shelf_edge = if sel_col == 0 {
            left_col_x
        } else {
            right_col_x + SHELF_W
        };
        route_outer_gutter(
            sel,
            sel_col,
            sel_cy,
            outer_shelf_edge,
            outer_reqs,
            &mut routes,
        );
    }

    routes.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.to.cmp(&b.to))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    routes
}

/// Distribute `count` ports strictly inside `[min_y, max_y]` in ascending order.
fn distribute_ports(count: usize, min_y: f32, max_y: f32) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![(min_y + max_y) * 0.5];
    }
    let step = (max_y - min_y) / (count - 1) as f32;
    (0..count).map(|i| min_y + i as f32 * step).collect()
}

fn route_center_gutter(
    sel: &TerritoryCard,
    sel_col: usize,
    sel_cy: f32,
    gutter_left: f32,
    gutter_right: f32,
    reqs: Vec<RouteRequest>,
    out: &mut Vec<BusRoute>,
) {
    let sel_edge_x = if sel_col == 0 {
        sel.x + sel.width
    } else {
        sel.x
    };

    let mut above: Vec<RouteRequest> = Vec::new();
    let mut level: Vec<RouteRequest> = Vec::new();
    let mut below: Vec<RouteRequest> = Vec::new();
    for req in reqs {
        if (req.target_y - sel_cy).abs() <= 6.0 {
            level.push(req);
        } else if req.target_y < sel_cy {
            above.push(req);
        } else {
            below.push(req);
        }
    }

    // Sort `above` highest target first (farthest from `sel` first).
    above.sort_by(|a, b| {
        a.target_y
            .total_cmp(&b.target_y)
            .then_with(|| a.peer_id.cmp(&b.peer_id))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    // Sort `below` lowest target first (farthest from `sel` first).
    below.sort_by(|a, b| {
        b.target_y
            .total_cmp(&a.target_y)
            .then_with(|| a.peer_id.cmp(&b.peer_id))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    level.sort_by(|a, b| {
        a.target_y
            .total_cmp(&b.target_y)
            .then_with(|| a.peer_id.cmp(&b.peer_id))
    });

    // Reserve non-overlapping port bands on `sel`'s inner edge so `above`,
    // `level`, and `below` bands never touch.
    let above_ports = distribute_ports(above.len(), sel.y + 4.0, sel_cy - 8.0);
    let below_ports_asc = distribute_ports(below.len(), sel_cy + 8.0, sel.y + sel.height - 4.0);

    // Emit straight horizontal fibers for level peers.
    for req in level {
        let peer_edge_x = if sel_col == 0 {
            req.target_x_left
        } else {
            req.target_x_right
        };
        let pts = vec![(sel_edge_x, req.target_y), (peer_edge_x, req.target_y)];
        out.push(make_bus(sel, &req, pts));
    }

    // Farther targets get lanes closer to `sel`; closer targets step away
    // toward the peer column. Combined with monotonic ports on `sel`, this
    // guarantees zero segment crossings.
    for (idx, (req, port_y)) in above.into_iter().zip(above_ports).enumerate() {
        let lane_x = if sel_col == 0 {
            gutter_left + GUTTER_CLEARANCE + idx as f32 * LANE_SPACING
        } else {
            gutter_right - GUTTER_CLEARANCE - idx as f32 * LANE_SPACING
        };
        let peer_edge_x = if sel_col == 0 {
            req.target_x_left
        } else {
            req.target_x_right
        };
        let pts = vec![
            (sel_edge_x, port_y),
            (lane_x, port_y),
            (lane_x, req.target_y),
            (peer_edge_x, req.target_y),
        ];
        out.push(make_bus(sel, &req, pts));
    }

    // `below` is sorted farthest-first (lowest `target_y` first), so its ports
    // run from bottom-most upward (`below_ports_asc.into_iter().rev()`).
    for (idx, (req, port_y)) in below
        .into_iter()
        .zip(below_ports_asc.into_iter().rev())
        .enumerate()
    {
        let lane_x = if sel_col == 0 {
            gutter_left + GUTTER_CLEARANCE + idx as f32 * LANE_SPACING
        } else {
            gutter_right - GUTTER_CLEARANCE - idx as f32 * LANE_SPACING
        };
        let peer_edge_x = if sel_col == 0 {
            req.target_x_left
        } else {
            req.target_x_right
        };
        let pts = vec![
            (sel_edge_x, port_y),
            (lane_x, port_y),
            (lane_x, req.target_y),
            (peer_edge_x, req.target_y),
        ];
        out.push(make_bus(sel, &req, pts));
    }
}

fn route_outer_gutter(
    sel: &TerritoryCard,
    sel_col: usize,
    sel_cy: f32,
    outer_shelf_edge: f32,
    reqs: Vec<RouteRequest>,
    out: &mut Vec<BusRoute>,
) {
    let sel_edge_x = if sel_col == 0 {
        sel.x
    } else {
        sel.x + sel.width
    };

    let mut above: Vec<RouteRequest> = Vec::new();
    let mut below: Vec<RouteRequest> = Vec::new();
    for req in reqs {
        if req.target_y < sel_cy {
            above.push(req);
        } else {
            below.push(req);
        }
    }

    // For concentric C-shaped nesting in an outer gutter:
    // - `above`: closest target first (`target_y` descending) gets INNER lane
    //   and HIGHEST port on `sel` so farther targets wrap cleanly outside it.
    above.sort_by(|a, b| {
        b.target_y
            .total_cmp(&a.target_y)
            .then_with(|| a.peer_id.cmp(&b.peer_id))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    // - `below`: closest target first (`target_y` ascending) gets INNER lane
    //   and LOWEST port on `sel` so farther targets wrap cleanly outside it.
    below.sort_by(|a, b| {
        a.target_y
            .total_cmp(&b.target_y)
            .then_with(|| a.peer_id.cmp(&b.peer_id))
            .then_with(|| a.kind.cmp(&b.kind))
    });

    let above_ports = distribute_ports(above.len(), sel.y + 4.0, sel_cy - 4.0);
    let below_ports_asc = distribute_ports(below.len(), sel_cy + 4.0, sel.y + sel.height - 4.0);

    for (idx, (req, port_y)) in above.into_iter().zip(above_ports).enumerate() {
        let lane_x = if sel_col == 0 {
            outer_shelf_edge - GUTTER_CLEARANCE - idx as f32 * LANE_SPACING
        } else {
            outer_shelf_edge + GUTTER_CLEARANCE + idx as f32 * LANE_SPACING
        };
        let peer_edge_x = if sel_col == 0 {
            req.target_x_left
        } else {
            req.target_x_right
        };
        let pts = vec![
            (sel_edge_x, port_y),
            (lane_x, port_y),
            (lane_x, req.target_y),
            (peer_edge_x, req.target_y),
        ];
        out.push(make_bus(sel, &req, pts));
    }

    for (idx, (req, port_y)) in below
        .into_iter()
        .zip(below_ports_asc.into_iter().rev())
        .enumerate()
    {
        let lane_x = if sel_col == 0 {
            outer_shelf_edge - GUTTER_CLEARANCE - idx as f32 * LANE_SPACING
        } else {
            outer_shelf_edge + GUTTER_CLEARANCE + idx as f32 * LANE_SPACING
        };
        let peer_edge_x = if sel_col == 0 {
            req.target_x_left
        } else {
            req.target_x_right
        };
        let pts = vec![
            (sel_edge_x, port_y),
            (lane_x, port_y),
            (lane_x, req.target_y),
            (peer_edge_x, req.target_y),
        ];
        out.push(make_bus(sel, &req, pts));
    }
}

fn make_bus(sel: &TerritoryCard, req: &RouteRequest, mut sel_to_peer: Vec<(f32, f32)>) -> BusRoute {
    match req.kind {
        BusKind::Uses => BusRoute {
            from: sel.id.clone(),
            to: req.peer_id.clone(),
            kind: BusKind::Uses,
            points: sel_to_peer,
        },
        BusKind::UsedBy => {
            sel_to_peer.reverse();
            BusRoute {
                from: req.peer_id.clone(),
                to: sel.id.clone(),
                kind: BusKind::UsedBy,
                points: sel_to_peer,
            }
        }
    }
}

/// Turns raw clustered group titles like `"Coded.tsx + 1"` or `"store.rs + 2"`
/// into clean beginner plain English (`"Coded & 1 more"`, `"Store & 2 more"`)
/// without extension jargon.
fn humanize_group_label(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if let Some((head, tail)) = trimmed.split_once(" + ") {
        let stem = head
            .rsplit('/')
            .next()
            .unwrap_or(head)
            .split_once('.')
            .map(|(s, _)| s)
            .unwrap_or(head);
        let clean_head = crate::plain::humanize_words(stem);
        let label_head = if clean_head.is_empty() {
            stem.to_string()
        } else {
            clean_head
        };
        if let Ok(extra) = tail.trim().parse::<usize>() {
            return format!("{label_head} & {extra} more");
        }
        return format!("{label_head} & {}", tail.trim());
    }
    if trimmed.contains(' ') {
        return trimmed.to_string();
    }
    let clean = crate::plain::humanize_words(trimmed);
    if clean.is_empty() {
        trimmed.to_string()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::extract;
    use crate::lang::{classify, FileClass};
    use crate::manifest::{Family, Manifest};
    use crate::resolve::{build_graph, ProjectFile};

    fn make_index(sources: &[(&str, &str)], deps: &[&str]) -> GraphIndex {
        let mut files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(crate::extract::count_lines(src)),
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let mut graph = build_graph(Path::new("/none"), &files).graph;
        graph.manifests = vec![Manifest {
            folder: String::new(),
            file: "package.json".to_string(),
            family: Family::Js,
            name: None,
            deps: deps.iter().map(|s| s.to_string()).collect(),
            program: false,
        }];
        GraphIndex::new(graph)
    }

    fn segments_intersect(a1: (f32, f32), a2: (f32, f32), b1: (f32, f32), b2: (f32, f32)) -> bool {
        let eps = 1e-3;
        let a_horiz = (a1.1 - a2.1).abs() < eps;
        let b_horiz = (b1.1 - b2.1).abs() < eps;
        let (ax_min, ax_max) = (a1.0.min(a2.0), a1.0.max(a2.0));
        let (ay_min, ay_max) = (a1.1.min(a2.1), a1.1.max(a2.1));
        let (bx_min, bx_max) = (b1.0.min(b2.0), b1.0.max(b2.0));
        let (by_min, by_max) = (b1.1.min(b2.1), b1.1.max(b2.1));

        match (a_horiz, b_horiz) {
            (true, true) => {
                (a1.1 - b1.1).abs() < eps && ax_max >= bx_min - eps && bx_max >= ax_min - eps
            }
            (false, false) => {
                (a1.0 - b1.0).abs() < eps && ay_max >= by_min - eps && by_max >= ay_min - eps
            }
            (true, false) => {
                b1.0 >= ax_min - eps
                    && b1.0 <= ax_max + eps
                    && a1.1 >= by_min - eps
                    && a1.1 <= by_max + eps
            }
            (false, true) => {
                a1.0 >= bx_min - eps
                    && a1.0 <= bx_max + eps
                    && b1.1 >= ay_min - eps
                    && b1.1 <= ay_max + eps
            }
        }
    }

    fn segment_hits_card_interior(p1: (f32, f32), p2: (f32, f32), card: &TerritoryCard) -> bool {
        let eps = 0.5;
        let x_min = p1.0.min(p2.0);
        let x_max = p1.0.max(p2.0);
        let y_min = p1.1.min(p2.1);
        let y_max = p1.1.max(p2.1);
        let rx0 = card.x + eps;
        let rx1 = card.x + card.width - eps;
        let ry0 = card.y + eps;
        let ry1 = card.y + card.height - eps;
        x_max > rx0 && x_min < rx1 && y_max > ry0 && y_min < ry1
    }

    #[test]
    fn groups_web_app_into_four_shelves_and_routes_zero_crossing_buses() {
        let index = make_index(
            &[
                ("index.html", "<html><body><div id='root'></div></body></html>\n"),
                ("src/styles.css", "body { margin: 0; }\n"),
                (
                    "src/main.tsx",
                    "import { App } from './App';\nexport function start() { return <App />; }\n",
                ),
                (
                    "src/App.tsx",
                    "import { MapView } from './MapView';\nimport { RehearsePanel } from './RehearsePanel';\nimport { Dock } from './Dock';\nimport { fetchData } from './api';\nexport function App() { fetchData(); return <Dock><MapView /><RehearsePanel /></Dock>; }\n",
                ),
                (
                    "src/MapView.tsx",
                    "import { Dock } from './Dock';\nimport { fetchData } from './api';\nexport function MapView() { fetchData(); return <Dock />; }\n",
                ),
                (
                    "src/RehearsePanel.tsx",
                    "import { Dock } from './Dock';\nimport { fetchData } from './api';\nimport { formatScore } from './format';\nexport function RehearsePanel() { fetchData(); formatScore(1); return <Dock />; }\n",
                ),
                (
                    "src/TourPanel.tsx",
                    "import { Dock } from './Dock';\nimport { fetchData } from './api';\nexport function TourPanel() { fetchData(); return <Dock />; }\n",
                ),
                ("src/Dock.tsx", "export function Dock() { return null; }\n"),
                ("src/api.ts", "export function fetchData() { return 1; }\n"),
                ("src/format.ts", "export function formatScore(n: number) { return n; }\n"),
            ],
            &["react", "vite"],
        );

        let scene = build_territory(&index, "layer:web-app", Some("src/App.tsx")).unwrap();
        assert!(!scene.clustered);
        let kinds: Vec<ShelfKind> = scene.shelves.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ShelfKind::StartsAndShell,
                ShelfKind::Screens,
                ShelfKind::SharedPieces,
                ShelfKind::DataAndHelpers,
            ]
        );

        // Verify deterministic output.
        let again = build_territory(&index, "layer:web-app", Some("src/App.tsx")).unwrap();
        assert_eq!(scene, again);

        // Check every card as selected: zero route crossings and zero card hits!
        let all_ids: Vec<String> = scene
            .shelves
            .iter()
            .flat_map(|s| s.cards.iter().map(|c| c.id.clone()))
            .collect();
        for id in &all_ids {
            let s = build_territory(&index, "layer:web-app", Some(id)).unwrap();
            let all_cards: Vec<&TerritoryCard> =
                s.shelves.iter().flat_map(|sh| sh.cards.iter()).collect();
            for route in &s.routes {
                assert!(route.points.len() >= 2);
                for seg in route.points.windows(2) {
                    let (p1, p2) = (seg[0], seg[1]);
                    assert!(
                        (p1.0 - p2.0).abs() < 1e-3 || (p1.1 - p2.1).abs() < 1e-3,
                        "non-orthogonal segment for {id}: {seg:?}"
                    );
                    for card in &all_cards {
                        assert!(
                            !segment_hits_card_interior(p1, p2, card),
                            "segment {seg:?} hit card {} when {id} selected",
                            card.id
                        );
                    }
                }
            }
            for i in 0..s.routes.len() {
                for j in (i + 1)..s.routes.len() {
                    for seg_a in s.routes[i].points.windows(2) {
                        for seg_b in s.routes[j].points.windows(2) {
                            assert!(
                                !segments_intersect(seg_a[0], seg_a[1], seg_b[0], seg_b[1]),
                                "routes crossed for selected={id}: {:?} vs {:?}",
                                s.routes[i],
                                s.routes[j]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn falls_back_to_expandable_clusters_past_twenty_files() {
        let mut owned: Vec<(String, String)> = Vec::new();
        for i in 0..25 {
            owned.push((
                format!("src/mod_{i:02}.ts"),
                format!("export function fn_{i}() {{ return {i}; }}\n"),
            ));
        }
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        let index = make_index(&borrowed, &[]);
        let scene = build_territory(&index, "layer:library", None).unwrap();
        assert!(scene.clustered);
        let total_cards: usize = scene.shelves.iter().map(|s| s.cards.len()).sum();
        assert!(total_cards <= TERRITORY_GROUP_LIMIT);
        assert!(scene
            .shelves
            .iter()
            .flat_map(|s| s.cards.iter())
            .all(|c| c.opens.is_some()));
    }

    #[test]
    fn bidirectional_and_same_column_buses_never_cross() {
        let index = make_index(
            &[
                (
                    "src/main.tsx",
                    "import { App } from './App';\nimport { Dock } from './Dock';\nexport function start() { return <Dock><App /></Dock>; }\n",
                ),
                (
                    "src/App.tsx",
                    "import { MapView } from './MapView';\nimport { Dock } from './Dock';\nimport { Nav } from './Nav';\nimport { apiCall } from './api';\nexport function App() { apiCall(); return <Dock><Nav /><MapView /></Dock>; }\n",
                ),
                (
                    "src/MapView.tsx",
                    "import { App } from './App';\nimport { TourPanel } from './TourPanel';\nimport { apiCall } from './api';\nexport function MapView() { apiCall(); return <TourPanel />; }\nexport function mapHelper() { return App; }\n",
                ),
                (
                    "src/TourPanel.tsx",
                    "import { MapView } from './MapView';\nimport { apiCall } from './api';\nexport function TourPanel() { apiCall(); return <MapView />; }\n",
                ),
                (
                    "src/Dock.tsx",
                    "import { Nav } from './Nav';\nexport function Dock() { return <Nav />; }\n",
                ),
                (
                    "src/Nav.tsx",
                    "import { Dock } from './Dock';\nexport function Nav() { return <Dock />; }\n",
                ),
                (
                    "src/api.ts",
                    "import { format } from './format';\nexport function apiCall() { return format(1); }\n",
                ),
                (
                    "src/format.ts",
                    "import { apiCall } from './api';\nexport function format(x: number) { return x + (apiCall ? 0 : 1); }\n",
                ),
            ],
            &["react"],
        );

        let all_ids = [
            "src/main.tsx",
            "src/App.tsx",
            "src/MapView.tsx",
            "src/TourPanel.tsx",
            "src/Dock.tsx",
            "src/Nav.tsx",
            "src/api.ts",
            "src/format.ts",
        ];
        for id in all_ids {
            let scene = build_territory(&index, "layer:web-app", Some(id)).unwrap();
            assert!(!scene.routes.is_empty(), "expected active routes for {id}");
            for i in 0..scene.routes.len() {
                for j in (i + 1)..scene.routes.len() {
                    for seg_a in scene.routes[i].points.windows(2) {
                        for seg_b in scene.routes[j].points.windows(2) {
                            assert!(
                                !segments_intersect(seg_a[0], seg_a[1], seg_b[0], seg_b[1]),
                                "crossing for selected={id}: {:?} vs {:?}",
                                scene.routes[i],
                                scene.routes[j]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_first_fact_that_holds_decides_the_shelf() {
        let facts = ShelfFacts::default;
        // A start, and a file that is not code, whatever else holds.
        assert_eq!(
            shelf_from_facts(ShelfFacts {
                starts: true,
                shows: 3,
                shown_by: 2,
                ..facts()
            }),
            ShelfKind::StartsAndShell
        );
        assert_eq!(
            shelf_from_facts(ShelfFacts {
                not_code: true,
                used_by: 5,
                uses: 1,
                ..facts()
            }),
            ShelfKind::StartsAndShell
        );
        // Shown by a file: a piece, even when it shows others itself.
        assert_eq!(
            shelf_from_facts(ShelfFacts {
                shown_by: 1,
                shows: 4,
                ..facts()
            }),
            ShelfKind::SharedPieces
        );
        // Shows others, and no file shows it.
        assert_eq!(
            shelf_from_facts(ShelfFacts {
                shows: 1,
                used_by: 1,
                uses: 3,
                ..facts()
            }),
            ShelfKind::Screens
        );
        // Used by several, and uses others.
        assert_eq!(
            shelf_from_facts(ShelfFacts {
                used_by: 2,
                uses: 1,
                ..facts()
            }),
            ShelfKind::SharedPieces
        );
        // All other code: used by many but uses nothing, used by one
        // file only, or linked with nothing.
        for (used_by, uses) in [(24, 0), (1, 8), (0, 1), (0, 0)] {
            assert_eq!(
                shelf_from_facts(ShelfFacts {
                    used_by,
                    uses,
                    ..facts()
                }),
                ShelfKind::DataAndHelpers,
                "used by {used_by}, uses {uses}"
            );
        }
        assert!(not_code("document", None));
        assert!(not_code("config", None));
        assert!(not_code("file", Some("css")));
        assert!(not_code("file", Some("html")));
        assert!(!not_code("file", Some("rust")));
    }

    #[test]
    fn group_labels_strip_extensions_into_plain_english() {
        assert_eq!(humanize_group_label("Coded.tsx + 1"), "Coded & 1 more");
        assert_eq!(humanize_group_label("StepBar.tsx + 2"), "Step Bar & 2 more");
        assert_eq!(humanize_group_label("store.rs + 1"), "Store & 1 more");
        assert_eq!(humanize_group_label("Web app"), "Web app");
    }

    #[test]
    fn quiz_territory_keeps_subject_and_all_four_choices_unclustered() {
        let mut owned: Vec<(String, String)> = Vec::new();
        for i in 0..24 {
            let next = (i + 1) % 24;
            owned.push((
                format!("src/file_{i:02}.ts"),
                format!(
                    "import {{ fn_{next:02} }} from './file_{next:02}';\nexport function fn_{i:02}() {{ return fn_{next:02}(); }}\n"
                ),
            ));
        }
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        let index = make_index(&borrowed, &["react"]);
        let choices = vec![
            "src/file_01.ts".to_string(),
            "src/file_07.ts".to_string(),
            "src/file_14.ts".to_string(),
            "src/file_21.ts".to_string(),
        ];
        let scene =
            build_territory_for_quiz(&index, "layer:web-app", Some("src/file_00.ts"), &choices)
                .expect("quiz scene");
        assert!(!scene.clustered);
        let card_ids: BTreeSet<&str> = scene
            .shelves
            .iter()
            .flat_map(|s| s.cards.iter().map(|c| c.id.as_str()))
            .collect();
        assert!(card_ids.contains("src/file_00.ts"));
        for cid in &choices {
            assert!(
                card_ids.contains(cid.as_str()),
                "missing quiz choice {cid} in {:?}",
                card_ids
            );
        }
    }

    // --- A measurement, not a check (issue #131) ---
    //
    // The desktop app lays the Flat map out again each time it draws the
    // window, so one layout must fit into a frame with room to spare.
    // `one_layout_of_the_flat_map` prints the time for every view of a
    // project that the Flat map can show, without a selected file and
    // with one. It is not part of the normal test run. Start it by hand,
    // with an optimized build, as the app is shipped:
    //
    //   UND_MEASURE_PROJECT=<a project folder> cargo test --release -p und-core \
    //     --lib one_layout_of_the_flat_map -- --ignored --nocapture

    /// How often each layout is run. The middle time is the one reported.
    const RUNS: usize = 25;
    /// At most this many views are measured, the nearest to the top first.
    const MOST_VIEWS: usize = 400;

    /// The middle and the longest of `RUNS` runs, in milliseconds.
    fn time_of(mut run: impl FnMut()) -> (f64, f64) {
        let mut times: Vec<std::time::Duration> = (0..RUNS)
            .map(|_| {
                let started = std::time::Instant::now();
                run();
                started.elapsed()
            })
            .collect();
        times.sort();
        let ms = |time: std::time::Duration| time.as_secs_f64() * 1000.0;
        (ms(times[RUNS / 2]), ms(times[RUNS - 1]))
    }

    #[test]
    #[ignore = "a measurement, started by hand with UND_MEASURE_PROJECT set"]
    fn one_layout_of_the_flat_map() {
        let Some(root) = std::env::var_os("UND_MEASURE_PROJECT").map(std::path::PathBuf::from)
        else {
            panic!("set UND_MEASURE_PROJECT to the folder of the project to measure");
        };
        let db_path =
            std::env::temp_dir().join(format!("und-layout-time-{}.db", std::process::id()));
        let report = crate::scan(&crate::ScanOptions {
            root,
            db_path: Some(db_path.clone()),
            force: true,
        })
        .unwrap();
        let graph = crate::store::Store::open(&report.db_path)
            .unwrap()
            .load_graph()
            .unwrap();
        let _ = std::fs::remove_file(&db_path);
        let index = GraphIndex::new(graph);

        // Every view a person can reach: the top, each part of the project,
        // and from there each card that opens a view of its own.
        let mut views: Vec<String> = vec![crate::view::ROOT_VIEW.to_string()];
        views.extend(index.overview().parts.iter().map(|part| part.id.clone()));
        let mut seen: std::collections::BTreeSet<String> = views.iter().cloned().collect();
        let mut next = 0;
        while next < views.len() && views.len() < MOST_VIEWS {
            if let Some(scene) = build_territory(&index, &views[next], None) {
                let cards = scene.shelves.iter().flat_map(|shelf| &shelf.cards);
                for opens in cards.filter_map(|card| card.opens.clone()) {
                    if seen.insert(opens.clone()) {
                        views.push(opens);
                    }
                }
            }
            next += 1;
        }

        // (middle ms, longest ms, cards, view, with a selected card)
        let mut rows: Vec<(f64, f64, usize, String, bool)> = Vec::new();
        for view in &views {
            let Some(scene) = build_territory(&index, view, None) else {
                continue;
            };
            let cards: Vec<&str> = scene
                .shelves
                .iter()
                .flat_map(|shelf| &shelf.cards)
                .map(|card| card.id.as_str())
                .collect();
            let (middle, longest) = time_of(|| {
                std::hint::black_box(build_territory(&index, view, None));
            });
            rows.push((middle, longest, cards.len(), view.clone(), false));
            // With a selected card the lines to and from it are laid out too.
            // The card with the most lines is the slowest case.
            let busiest = cards.iter().max_by_key(|card| {
                build_territory(&index, view, Some(card)).map_or(0, |scene| scene.routes.len())
            });
            if let Some(card) = busiest {
                let (middle, longest) = time_of(|| {
                    std::hint::black_box(build_territory(&index, view, Some(card)));
                });
                rows.push((middle, longest, cards.len(), view.clone(), true));
            }
        }
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));

        println!(
            "{} files ({} of code), {} views measured, {RUNS} runs each",
            report.files_total,
            report.code_files,
            views.len()
        );
        println!("The slowest layouts (middle ms, longest ms, cards, view):");
        for (middle, longest, cards, view, selected) in rows.iter().take(10) {
            let selected = if *selected { ", one card selected" } else { "" };
            println!("  {middle:7.3}  {longest:7.3}  {cards:4}  {view}{selected}");
        }
        let total: f64 = rows.iter().map(|row| row.0).sum();
        println!(
            "The middle of all layouts: {:.3} ms",
            total / rows.len().max(1) as f64
        );
    }
}
