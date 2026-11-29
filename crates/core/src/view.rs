//! Turns the stored graph into small pictures ("views") for the map.
//!
//! A big project has thousands of nodes. Drawing them all at once is
//! unreadable, so the map shows one level at a time:
//!
//!   project -> layers -> folders -> files -> functions and classes
//!
//! Each view lists the things directly inside one container, plus arrows
//! that add up all the connections between them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;

use crate::layers::{layer_by_id, layer_of, Layer, LAYERS};
use crate::layout::layered_layout;
use crate::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};

mod groups;
use groups::{group_files, FileGroup, GROUP_LIMIT};

/// A layer view with this many files or fewer shows the files directly.
/// Above it, files are grouped by folder.
const FLAT_LIMIT: usize = GROUP_LIMIT;

/// The id of the top view.
pub const ROOT_VIEW: &str = "root";

/// The id of the layer that holds the tests.
const TEST_LAYER: &str = "test";

/// The whole graph held in memory, with lookup tables.
pub struct GraphIndex {
    pub(crate) nodes: Vec<Node>,
    pub(crate) by_id: HashMap<String, usize>,
    /// Node number -> numbers of the nodes directly inside it.
    pub(crate) children: Vec<Vec<usize>>,
    /// All edges except `contains` (containment is in `children`).
    pub(crate) edges: Vec<Edge>,
    /// Edge ends as node numbers, in the same order as `edges`.
    pub(crate) edge_ends: Vec<(usize, usize)>,
    /// Node number -> number of the file it is (or is inside).
    pub(crate) file_of: Vec<Option<usize>>,
    /// Node number -> its layer (set for file nodes only).
    pub(crate) layer_of: Vec<Option<&'static Layer>>,
    /// Node number -> how many other things use it, not counting tests.
    /// The box on the map and the "Used by" list of the panel both show
    /// this number.
    pub(crate) users: Vec<usize>,
    /// Layer id -> its files, sorted by path.
    layer_files: HashMap<&'static str, Vec<usize>>,
    /// The files where the program starts. See `route.rs`.
    pub(crate) entries: OnceLock<Vec<usize>>,
    /// (layer id, folder) -> what its view shows. Worked out once each.
    listings: Mutex<HashMap<(&'static str, String), Arc<LayerListing>>>,
}

/// One thing drawn in a view.
#[derive(Debug, Clone, Serialize)]
pub struct ViewNode {
    /// For a file or symbol: its graph id. For a layer or folder group: the
    /// id of the view that opens it.
    pub id: String,
    pub label: String,
    /// `layer`, `folder`, `file`, `document`, `config`, `function`, `class`.
    pub kind: String,
    pub subkind: Option<String>,
    /// How many files or symbols are inside (1 for a leaf).
    pub weight: usize,
    /// The view to open when the user goes into this node, if it has one.
    pub opens: Option<String>,
    pub path: Option<String>,
    pub description: Option<String>,
    /// Connections to things outside this view.
    pub outside_in: usize,
    pub outside_out: usize,
    /// How many other boxes of this view use this one, and how many it uses.
    pub used_by: usize,
    pub uses: usize,
    /// For a file or symbol: how many things in the whole project use it,
    /// not counting tests. The same number as the panel's "Used by".
    pub users: usize,
    /// `true` when the program starts in this box: it is, or holds, one
    /// of the files where the program starts.
    pub starts: bool,
    /// The middle of the box: `x` in box widths, `y` in rows.
    pub x: f64,
    pub y: f64,
    /// For a group of files: the ids of its files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
}

/// A line in a view: `src` uses `dst`. It can stand for many edges of the
/// graph, and for both directions when the two boxes use each other.
#[derive(Debug, Clone, Serialize)]
pub struct ViewEdge {
    pub src: String,
    pub dst: String,
    /// How many graph edges lead from `src` to `dst`.
    pub count: usize,
    /// How many lead back from `dst` to `src`. Never more than `count`;
    /// zero for a one-way line.
    pub back_count: usize,
    /// The kinds of the edges from `src` to `dst`, e.g. `["calls", "imports"]`.
    pub kinds: Vec<&'static str>,
    /// The kinds of the edges back from `dst` to `src`. Empty for a
    /// one-way line.
    pub back_kinds: Vec<&'static str>,
    /// `true` when none of those edges is proven.
    pub inferred_only: bool,
    /// `true` when other lines of the view already lead from `src` to
    /// `dst`. The map hides such a line until one of its boxes is chosen.
    pub implied: bool,
    /// Points the line passes on its way, in the units of the boxes.
    pub points: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Crumb {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    /// The path from the project down to this view.
    pub breadcrumb: Vec<Crumb>,
    pub nodes: Vec<ViewNode>,
    pub edges: Vec<ViewEdge>,
}

/// A node next to the one being inspected.
#[derive(Debug, Clone, Serialize)]
pub struct Neighbor {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub path: Option<String>,
    pub edge_kind: &'static str,
    pub confidence: &'static str,
    pub line: Option<u32>,
    /// `true` when the neighbor is a test. Tests have lists of their own.
    pub test: bool,
}

/// Everything the side panel shows about one node.
#[derive(Debug, Clone, Serialize)]
pub struct NodeDetail {
    #[serde(flatten)]
    pub node: Node,
    pub layer: Option<&'static str>,
    /// The view in which this node is drawn.
    pub home_view: String,
    /// The view that shows what is inside this node, if anything is.
    pub opens: Option<String>,
    /// `true` when this node is a test or sits inside one.
    pub test: bool,
    pub uses: Vec<Neighbor>,
    pub used_by: Vec<Neighbor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub subkind: Option<String>,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub home_view: String,
}

/// A child of a view while it is being built.
struct Child {
    id: String,
    label: String,
    kind: String,
    subkind: Option<String>,
    weight: usize,
    opens: Option<String>,
    path: Option<String>,
    description: Option<String>,
    /// For a group of files: the ids of its files.
    members: Vec<String>,
}

/// The boxes of one view before they are laid out.
struct Frame<'a> {
    id: String,
    title: String,
    description: Option<String>,
    breadcrumb: Vec<Crumb>,
    children: Vec<Child>,
    /// Which child holds a graph node. `None` when the view does not show it.
    member: Box<dyn Fn(usize) -> Option<usize> + 'a>,
}

/// What a layer view contains at one folder: sub-folders and files.
struct LayerListing {
    /// The folder the view is for.
    base: String,
    /// The folder whose contents are shown, after skipping levels that
    /// would teach nothing (see `layer_listing`).
    prefix: String,
    /// (folder path ending in `/`, number of files inside), sorted.
    folders: Vec<(String, usize)>,
    /// File node numbers shown directly, sorted by path.
    files: Vec<usize>,
    /// Files that use each other, shown as one box per group when the view
    /// would have too many boxes. Their files are not in `files`.
    groups: Vec<FileGroup>,
}

impl LayerListing {
    /// The words on the box of a folder or file of this listing: its path
    /// from the folder shown, or from the folder of the view for the few
    /// boxes kept beside it.
    fn label_of<'p>(&self, path: &'p str) -> &'p str {
        path.strip_prefix(self.prefix.as_str())
            .or_else(|| path.strip_prefix(self.base.as_str()))
            .unwrap_or(path)
    }
}

impl GraphIndex {
    pub fn new(graph: Graph) -> GraphIndex {
        let Graph { nodes, edges } = graph;
        let by_id: HashMap<String, usize> = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();

        let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (index, node) in nodes.iter().enumerate() {
            if let Some(parent) = node.parent.as_ref().and_then(|p| by_id.get(p)) {
                children[*parent].push(index);
            }
        }
        // Symbols in file order, everything else by name.
        for list in &mut children {
            list.sort_by(|&a, &b| {
                (nodes[a].start_line, &nodes[a].id).cmp(&(nodes[b].start_line, &nodes[b].id))
            });
        }

        let is_file = |node: &Node| {
            matches!(
                node.kind,
                NodeKind::File | NodeKind::Document | NodeKind::Config
            )
        };
        let mut file_of = vec![None; nodes.len()];
        let mut layers = vec![None; nodes.len()];
        for (index, node) in nodes.iter().enumerate() {
            if is_file(node) {
                file_of[index] = Some(index);
                layers[index] = Some(layer_of(&node.id, node.kind));
            } else if let Some(path) = &node.path {
                file_of[index] = by_id.get(path).copied();
            }
        }

        let mut kept_edges = Vec::new();
        let mut edge_ends = Vec::new();
        for edge in edges {
            if edge.kind == EdgeKind::Contains {
                continue;
            }
            let (Some(&src), Some(&dst)) = (by_id.get(&edge.src), by_id.get(&edge.dst)) else {
                continue;
            };
            edge_ends.push((src, dst));
            kept_edges.push(edge);
        }

        let is_test = |index: usize| {
            file_of[index]
                .and_then(|file| layers[file])
                .is_some_and(|layer| layer.id == TEST_LAYER)
        };
        let mut user_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (edge, &(src, dst)) in kept_edges.iter().zip(&edge_ends) {
            // A test counts as a user only of other tests.
            if edge.kind != EdgeKind::TestedBy && (!is_test(src) || is_test(dst)) {
                user_pairs.insert((dst, src));
            }
        }
        let mut users = vec![0usize; nodes.len()];
        for (dst, _) in user_pairs {
            users[dst] += 1;
        }

        let mut layer_files: HashMap<&'static str, Vec<usize>> = HashMap::new();
        for (index, layer) in layers.iter().enumerate() {
            if let Some(layer) = layer {
                layer_files.entry(layer.id).or_default().push(index);
            }
        }
        for files in layer_files.values_mut() {
            files.sort_by(|&a, &b| nodes[a].id.cmp(&nodes[b].id));
        }

        GraphIndex {
            nodes,
            by_id,
            children,
            edges: kept_edges,
            edge_ends,
            file_of,
            layer_of: layers,
            users,
            layer_files,
            entries: OnceLock::new(),
            listings: Mutex::new(HashMap::new()),
        }
    }

    /// `true` when the node is a test file or sits inside one.
    pub(crate) fn is_test(&self, index: usize) -> bool {
        self.file_of[index]
            .and_then(|file| self.layer_of[file])
            .is_some_and(|layer| layer.id == TEST_LAYER)
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Language name -> number of source files.
    pub fn languages(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for node in &self.nodes {
            if node.kind == NodeKind::File {
                if let Some(language) = &node.subkind {
                    *counts.entry(language.clone()).or_insert(0) += 1;
                }
            }
        }
        counts
    }

    /// Is `path` a file of the graph? Used before reading it from disk.
    pub fn has_file(&self, path: &str) -> bool {
        self.by_id
            .get(path)
            .is_some_and(|&index| self.file_of[index] == Some(index))
    }

    // -----------------------------------------------------------------------
    // Views
    // -----------------------------------------------------------------------

    /// Build the view with this id. `None` when nothing has that id.
    pub fn view(&self, id: &str) -> Option<View> {
        self.frame(id).map(|frame| self.finish_view(frame))
    }

    /// The boxes of the view with this id, before they are laid out.
    fn frame(&self, id: &str) -> Option<Frame<'_>> {
        if id == ROOT_VIEW {
            return Some(self.root_frame());
        }
        if let Some(rest) = id.strip_prefix("layer:") {
            let (layer_id, prefix) = rest.split_once('|').unwrap_or((rest, ""));
            return Some(self.layer_frame(layer_by_id(layer_id)?, prefix));
        }
        if let Some(rest) = id.strip_prefix("group:") {
            let (layer_id, anchor) = rest.split_once('|')?;
            return self.group_frame(layer_by_id(layer_id)?, anchor);
        }
        self.by_id.get(id).map(|&index| self.node_frame(index))
    }

    /// The id of the box of view `view_id` that holds graph node `node`:
    /// the node itself, or the folder, layer, file or class it is inside.
    /// `None` when the view does not show the node.
    pub fn box_in_view(&self, view_id: &str, node: usize) -> Option<String> {
        self.boxes_of(view_id, &[node]).pop().flatten()
    }

    /// `box_in_view` for many nodes, with the view worked out once.
    pub(crate) fn boxes_of(&self, view_id: &str, nodes: &[usize]) -> Vec<Option<String>> {
        let Some(frame) = self.frame(view_id) else {
            return vec![None; nodes.len()];
        };
        nodes
            .iter()
            .map(|&node| (frame.member)(node).map(|child| frame.children[child].id.clone()))
            .collect()
    }

    /// The files of a layer, sorted by path.
    fn files_in_layer(&self, layer: &Layer) -> &[usize] {
        self.layer_files.get(layer.id).map_or(&[], Vec::as_slice)
    }

    fn root_frame(&self) -> Frame<'_> {
        let mut children = Vec::new();
        let mut child_of_layer: HashMap<&str, usize> = HashMap::new();
        for layer in LAYERS {
            let count = self.files_in_layer(layer).len();
            if count == 0 {
                continue;
            }
            child_of_layer.insert(layer.id, children.len());
            children.push(Child {
                id: format!("layer:{}", layer.id),
                label: layer.name.to_string(),
                kind: "layer".to_string(),
                subkind: None,
                weight: count,
                opens: Some(format!("layer:{}", layer.id)),
                path: None,
                description: Some(layer.description.to_string()),
                members: Vec::new(),
            });
        }
        Frame {
            id: ROOT_VIEW.to_string(),
            title: "Project".to_string(),
            description: Some(
                "The layers of this project. Open a layer to see its files.".to_string(),
            ),
            breadcrumb: vec![Crumb {
                id: ROOT_VIEW.to_string(),
                label: "Project".to_string(),
            }],
            children,
            member: Box::new(move |node: usize| {
                let layer = self.layer_of[self.file_of[node]?]?;
                child_of_layer.get(layer.id).copied()
            }),
        }
    }

    /// Work out what the layer view of the folder `base` shows.
    ///
    /// A level that would teach nothing is skipped: a folder that holds
    /// only one sub-folder, or one where a single sub-folder holds four
    /// fifths of the files and at most three other boxes are left. Then
    /// that sub-folder's contents are shown in place, with the few other
    /// boxes beside them.
    fn layer_listing(&self, layer: &'static Layer, base: &str) -> Arc<LayerListing> {
        let key = (layer.id, base.to_string());
        let mut known = self
            .listings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        known
            .entry(key)
            .or_insert_with(|| Arc::new(self.make_listing(layer, base)))
            .clone()
    }

    fn make_listing(&self, layer: &Layer, base: &str) -> LayerListing {
        let mut prefix = base.to_string();
        let mut all: Vec<usize> = self
            .files_in_layer(layer)
            .iter()
            .copied()
            .filter(|&index| self.nodes[index].id.starts_with(base))
            .collect();
        // Boxes kept from the levels that were skipped.
        let mut kept_folders: Vec<(String, usize)> = Vec::new();
        let mut kept_files: Vec<usize> = Vec::new();

        let (mut folders, mut files) = loop {
            if all.len() <= FLAT_LIMIT {
                break (Vec::new(), all);
            }
            let mut folders: BTreeMap<String, usize> = BTreeMap::new();
            let mut files = Vec::new();
            for &index in &all {
                let rest = &self.nodes[index].id[prefix.len()..];
                match rest.split_once('/') {
                    Some((folder, _)) => {
                        *folders.entry(format!("{prefix}{folder}/")).or_insert(0) += 1
                    }
                    None => files.push(index),
                }
            }
            // The biggest folder; of two the same size, the first by name.
            let biggest = folders
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                .map(|(folder, &count)| (folder.clone(), count));
            if let Some((big, count)) = biggest {
                let others = folders.len() - 1 + files.len();
                let kept = kept_folders.len() + kept_files.len();
                if others == 0 || (count * 5 >= all.len() * 4 && kept + others <= 3) {
                    kept_folders.extend(folders.into_iter().filter(|(folder, _)| *folder != big));
                    kept_files.extend(files);
                    all.retain(|&index| self.nodes[index].id.starts_with(big.as_str()));
                    prefix = big;
                    continue;
                }
            }
            break (folders.into_iter().collect(), files);
        };
        folders.extend(kept_folders);
        folders.sort();
        files.extend(kept_files);
        files.sort_by(|&a, &b| self.nodes[a].id.cmp(&self.nodes[b].id));
        // A file where the program starts keeps a box of its own, so the
        // map can always point at the start.
        let (alone, groupable): (Vec<usize>, Vec<usize>) = files
            .iter()
            .partition(|file| self.entry_files().contains(file));
        let door = |file: usize| {
            let name = self.nodes[file].name.as_str();
            let stem = name.split('.').next().unwrap_or(name);
            matches!(
                stem,
                "lib" | "mod" | "main" | "index" | "__init__" | "__main__"
            )
        };
        let groups = group_files(
            &groupable,
            folders.len() + alone.len(),
            &self.file_links().1,
            &self.users,
            &door,
        );
        let grouped: BTreeSet<usize> = groups
            .iter()
            .flat_map(|group| group.members.iter().copied())
            .collect();
        files.retain(|file| !grouped.contains(file));
        LayerListing {
            base: base.to_string(),
            prefix,
            folders,
            files,
            groups,
        }
    }

    /// The id of the view of a group of files.
    fn group_id(&self, layer: &Layer, group: &FileGroup) -> String {
        format!("group:{}|{}", layer.id, self.nodes[group.anchor].id)
    }

    /// The words on the box of a group: "transcript.rs + 8".
    fn group_label(&self, listing: &LayerListing, group: &FileGroup) -> String {
        if group.loose {
            return format!("{} files on their own", group.members.len());
        }
        format!(
            "{} + {}",
            listing.label_of(&self.nodes[group.anchor].id),
            group.members.len() - 1
        )
    }

    /// What a group's box says when zoomed in: the files it holds besides
    /// the one it is named after.
    fn group_text(&self, listing: &LayerListing, group: &FileGroup) -> String {
        if group.loose {
            return "These files do not use, and are not used by, the other files here."
                .to_string();
        }
        let rest = &group.members[1..];
        let names: Vec<&str> = rest
            .iter()
            .take(3)
            .map(|&file| listing.label_of(&self.nodes[file].id))
            .collect();
        let more = rest.len() - names.len();
        match (names.as_slice(), more) {
            ([one], 0) => format!("With {one}."),
            (_, 0) => format!(
                "With {} and {}.",
                names[..names.len() - 1].join(", "),
                names[names.len() - 1]
            ),
            _ => format!("With {} and {more} more.", names.join(", ")),
        }
    }

    /// The box of a group in its folder's view.
    fn group_child(&self, layer: &Layer, listing: &LayerListing, group: &FileGroup) -> Child {
        let id = self.group_id(layer, group);
        let mut members: Vec<String> = group
            .members
            .iter()
            .map(|&file| self.nodes[file].id.clone())
            .collect();
        members.sort();
        Child {
            id: id.clone(),
            label: self.group_label(listing, group),
            kind: "group".to_string(),
            subkind: None,
            weight: group.members.len(),
            opens: Some(id),
            path: None,
            description: Some(self.group_text(listing, group)),
            members,
        }
    }

    fn layer_frame(&self, layer: &'static Layer, prefix: &str) -> Frame<'_> {
        let listing = self.layer_listing(layer, prefix);
        let mut children = Vec::new();
        // File node number -> child number.
        let mut child_of_file: HashMap<usize, usize> = HashMap::new();

        for (folder, count) in &listing.folders {
            let child = children.len();
            for &index in self.files_in_layer(layer) {
                if self.nodes[index].id.starts_with(folder.as_str()) {
                    child_of_file.insert(index, child);
                }
            }
            let view_id = format!("layer:{}|{}", layer.id, folder);
            children.push(Child {
                id: view_id.clone(),
                label: listing.label_of(folder).to_string(),
                kind: "folder".to_string(),
                subkind: None,
                weight: *count,
                opens: Some(view_id),
                path: Some(folder.clone()),
                description: None,
                members: Vec::new(),
            });
        }
        for group in &listing.groups {
            for &file in &group.members {
                child_of_file.insert(file, children.len());
            }
            children.push(self.group_child(layer, &listing, group));
        }
        for &index in &listing.files {
            child_of_file.insert(index, children.len());
            let id = &self.nodes[index].id;
            let shown_from = &id[..id.len() - listing.label_of(id).len()];
            children.push(self.child_for_node(index, shown_from));
        }

        let mut breadcrumb = vec![
            Crumb {
                id: ROOT_VIEW.to_string(),
                label: "Project".to_string(),
            },
            Crumb {
                id: format!("layer:{}", layer.id),
                label: layer.name.to_string(),
            },
        ];
        let id = if prefix.is_empty() {
            format!("layer:{}", layer.id)
        } else {
            let id = format!("layer:{}|{}", layer.id, prefix);
            let (mut folders, inside) = self.folder_crumbs(layer, prefix);
            breadcrumb.append(&mut folders);
            // An address typed by hand can name a folder that no view
            // offers. It still gets a step of its own.
            if breadcrumb.last().is_none_or(|last| last.id != id) {
                breadcrumb.push(Crumb {
                    id: id.clone(),
                    label: prefix.get(inside.len()..).unwrap_or(prefix).to_string(),
                });
            }
            id
        };
        let title = if prefix.is_empty() {
            layer.name.to_string()
        } else {
            format!("{} / {}", layer.name, prefix)
        };
        let mut description = layer.description.to_string();
        if listing.prefix != listing.base {
            // The folder that was skipped is not in the breadcrumb, so say it.
            description = format!(
                "{}. Shown here: what is inside {}.",
                description.trim_end_matches('.'),
                &listing.prefix[listing.base.len()..]
            );
        }

        Frame {
            id,
            title,
            description: Some(description),
            breadcrumb,
            children,
            member: Box::new(move |node: usize| child_of_file.get(&self.file_of[node]?).copied()),
        }
    }

    /// The view of the files of one group. `anchor` is the file the group
    /// is named after. When a new scan has put that file in another group,
    /// or in none, the view of where it is now is given instead, with its
    /// own id.
    fn group_frame(&self, layer: &'static Layer, anchor: &str) -> Option<Frame<'_>> {
        let &file = self.by_id.get(anchor)?;
        if self.layer_of[file].map(|l| l.id) != Some(layer.id) {
            return None;
        }
        let (folders, inside) = self.folder_crumbs(layer, anchor);
        let listing = self.layer_listing(layer, &inside);
        let Some(group) = listing
            .groups
            .iter()
            .find(|group| group.members.contains(&file))
        else {
            return Some(self.layer_frame(layer, &inside));
        };
        let mut files = group.members.clone();
        files.sort_by(|&a, &b| self.nodes[a].id.cmp(&self.nodes[b].id));
        let child_of_file: HashMap<usize, usize> =
            files.iter().enumerate().map(|(i, &f)| (f, i)).collect();
        let children = files
            .iter()
            .map(|&index| {
                let id = &self.nodes[index].id;
                let shown_from = &id[..id.len() - listing.label_of(id).len()];
                self.child_for_node(index, shown_from)
            })
            .collect();
        let mut breadcrumb = vec![
            Crumb {
                id: ROOT_VIEW.to_string(),
                label: "Project".to_string(),
            },
            Crumb {
                id: format!("layer:{}", layer.id),
                label: layer.name.to_string(),
            },
        ];
        breadcrumb.extend(folders);
        let label = self.group_label(&listing, group);
        let description = if group.loose {
            "Files that do not use, and are not used by, the other files next to them.".to_string()
        } else {
            format!(
                "{} and the {} files that work most closely with it.",
                listing.label_of(&self.nodes[group.anchor].id),
                group.members.len() - 1
            )
        };
        Some(Frame {
            id: self.group_id(layer, group),
            title: label,
            description: Some(description),
            breadcrumb,
            children,
            member: Box::new(move |node: usize| child_of_file.get(&self.file_of[node]?).copied()),
        })
    }

    /// The view of what is inside one file or one symbol.
    fn node_frame(&self, container: usize) -> Frame<'_> {
        let node = &self.nodes[container];
        let children: Vec<Child> = self.children[container]
            .iter()
            .map(|&child| self.child_for_node(child, ""))
            .collect();
        let child_number: HashMap<usize, usize> = self.children[container]
            .iter()
            .enumerate()
            .map(|(i, &n)| (n, i))
            .collect();

        Frame {
            id: node.id.clone(),
            title: node.name.clone(),
            description: node.doc.clone().or_else(|| node.signature.clone()),
            breadcrumb: self.breadcrumb_for(container),
            children,
            // A node belongs to the child that it is, or that it sits inside.
            member: Box::new(move |mut current: usize| loop {
                if let Some(&child) = child_number.get(&current) {
                    return Some(child);
                }
                let parent = self.nodes[current].parent.as_ref()?;
                current = *self.by_id.get(parent)?;
            }),
        }
    }

    /// The folder views that lead from a layer down to `path` (a folder
    /// or a file), outermost first: every view the user would open on the
    /// way there, ending with the group a file is in, if any. Also gives
    /// the folder of the last folder view.
    fn folder_crumbs(&self, layer: &'static Layer, path: &str) -> (Vec<Crumb>, String) {
        let mut crumbs = Vec::new();
        let mut inside = String::new();
        loop {
            let listing = self.layer_listing(layer, &inside);
            let Some((folder, _)) = listing
                .folders
                .iter()
                .find(|(folder, _)| path.starts_with(folder.as_str()))
                .cloned()
            else {
                let file = self.by_id.get(path);
                let group = listing
                    .groups
                    .iter()
                    .find(|group| file.is_some_and(|file| group.members.contains(file)));
                if let Some(group) = group {
                    crumbs.push(Crumb {
                        id: self.group_id(layer, group),
                        label: self.group_label(&listing, group),
                    });
                }
                return (crumbs, inside);
            };
            crumbs.push(Crumb {
                id: format!("layer:{}|{}", layer.id, folder),
                // The same words as on the folder's box.
                label: listing.label_of(&folder).to_string(),
            });
            inside = folder;
        }
    }

    fn breadcrumb_for(&self, index: usize) -> Vec<Crumb> {
        // Symbol chain up to the file, innermost last.
        let mut chain = vec![index];
        let mut current = index;
        while self.file_of[current] != Some(current) {
            let Some(parent) = self.nodes[current]
                .parent
                .as_ref()
                .and_then(|p| self.by_id.get(p))
            else {
                break;
            };
            current = *parent;
            chain.push(current);
        }
        chain.reverse();

        let mut crumbs = vec![Crumb {
            id: ROOT_VIEW.to_string(),
            label: "Project".to_string(),
        }];
        if let Some(layer) = self.file_of[index].and_then(|file| self.layer_of[file]) {
            crumbs.push(Crumb {
                id: format!("layer:{}", layer.id),
                label: layer.name.to_string(),
            });
            if let Some(file) = self.file_of[index] {
                crumbs.append(&mut self.folder_crumbs(layer, &self.nodes[file].id).0);
            }
        }
        // The folders are steps of their own, so a file is called by its
        // name, like on its box.
        let inside = crumbs
            .iter()
            .rev()
            .find(|crumb| crumb.id.starts_with("layer:"))
            .and_then(|crumb| crumb.id.split_once('|'))
            .map(|(_, folder)| folder.to_string())
            .unwrap_or_default();
        for node in chain {
            let node = &self.nodes[node];
            let label = if node.kind == NodeKind::Module {
                node.id
                    .strip_prefix(inside.as_str())
                    .unwrap_or(&node.id)
                    .to_string()
            } else {
                node.name.clone()
            };
            crumbs.push(Crumb {
                id: node.id.clone(),
                label,
            });
        }
        crumbs
    }

    fn child_for_node(&self, index: usize, strip_prefix: &str) -> Child {
        let node = &self.nodes[index];
        let is_file = self.file_of[index] == Some(index);
        let label = if is_file {
            node.id
                .strip_prefix(strip_prefix)
                .unwrap_or(&node.id)
                .to_string()
        } else {
            node.name.clone()
        };
        let has_children = !self.children[index].is_empty();
        Child {
            id: node.id.clone(),
            label,
            kind: node.kind.as_str().to_string(),
            subkind: node.subkind.clone(),
            weight: 1 + self.descendant_count(index),
            opens: has_children.then(|| node.id.clone()),
            path: node.path.clone(),
            // Words for people only: a signature tells a beginner nothing.
            description: node.doc.clone().or_else(|| node.summary.clone()),
            members: Vec::new(),
        }
    }

    fn descendant_count(&self, index: usize) -> usize {
        self.children[index]
            .iter()
            .map(|&child| 1 + self.descendant_count(child))
            .sum()
    }

    /// Add up the edges between the children, lay the view out, and build
    /// the final `View`. `member` says which child a graph node belongs to
    /// (`None` when the node is outside this view).
    fn finish_view(&self, frame: Frame<'_>) -> View {
        let Frame {
            id,
            title,
            description,
            breadcrumb,
            children,
            member,
        } = frame;
        struct Total {
            count: usize,
            kinds: Vec<&'static str>,
            any_exact: bool,
        }
        let mut totals: BTreeMap<(usize, usize), Total> = BTreeMap::new();
        let mut outside_in = vec![0usize; children.len()];
        let mut outside_out = vec![0usize; children.len()];

        // Membership is asked for many times per node, so remember answers.
        let mut cache: HashMap<usize, Option<usize>> = HashMap::new();
        let mut cached_member = |node: usize| *cache.entry(node).or_insert_with(|| member(node));

        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            // "tested by" points the opposite way of the import it comes
            // from, so drawing both would just double every arrow.
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            match (cached_member(src), cached_member(dst)) {
                (Some(a), Some(b)) if a != b => {
                    let total = totals.entry((a, b)).or_insert(Total {
                        count: 0,
                        kinds: Vec::new(),
                        any_exact: false,
                    });
                    total.count += 1;
                    if !total.kinds.contains(&edge.kind.as_str()) {
                        total.kinds.push(edge.kind.as_str());
                    }
                    total.any_exact |= edge.confidence == Confidence::Exact;
                }
                (Some(a), None) => outside_out[a] += 1,
                (None, Some(b)) => outside_in[b] += 1,
                _ => {}
            }
        }

        let links: Vec<(usize, usize, usize)> = totals
            .iter()
            .map(|(&(a, b), total)| (a, b, total.count))
            .collect();
        let mut used_by = vec![0usize; children.len()];
        let mut uses = vec![0usize; children.len()];
        for &(a, b, _) in &links {
            uses[a] += 1;
            used_by[b] += 1;
        }
        let mut starts = vec![false; children.len()];
        for &entry in self.entry_files() {
            if let Some(child) = member(entry) {
                starts[child] = true;
            }
        }
        let layout = layered_layout(children.len(), &links);
        let positions = layout.positions;

        let edges = layout
            .lines
            .into_iter()
            .map(|line| {
                // One line can stand for both directions between two boxes.
                let mut any_exact = false;
                let mut kinds_of = |pair| {
                    let total = totals.get(&pair);
                    any_exact |= total.is_some_and(|total| total.any_exact);
                    let mut kinds: Vec<&'static str> =
                        total.map(|total| total.kinds.clone()).unwrap_or_default();
                    kinds.sort_unstable();
                    kinds
                };
                let kinds = kinds_of((line.from, line.to));
                let back_kinds = kinds_of((line.to, line.from));
                ViewEdge {
                    src: children[line.from].id.clone(),
                    dst: children[line.to].id.clone(),
                    count: line.count,
                    back_count: line.back_count,
                    kinds,
                    back_kinds,
                    inferred_only: !any_exact,
                    implied: line.implied,
                    points: line.points,
                }
            })
            .collect();
        let nodes = children
            .into_iter()
            .enumerate()
            .map(|(i, child)| ViewNode {
                users: self
                    .by_id
                    .get(&child.id)
                    .map_or(0, |&node| self.users[node]),
                id: child.id,
                label: child.label,
                kind: child.kind,
                subkind: child.subkind,
                weight: child.weight,
                opens: child.opens,
                path: child.path,
                description: child.description,
                outside_in: outside_in[i],
                outside_out: outside_out[i],
                used_by: used_by[i],
                uses: uses[i],
                starts: starts[i],
                x: positions[i].0,
                y: positions[i].1,
                members: child.members,
            })
            .collect();

        View {
            id,
            title,
            description,
            breadcrumb,
            nodes,
            edges,
        }
    }

    // -----------------------------------------------------------------------
    // Details and search
    // -----------------------------------------------------------------------

    /// The id of the view in which a node is drawn.
    pub(crate) fn home_view_of(&self, index: usize) -> String {
        let node = &self.nodes[index];
        if self.file_of[index] == Some(index) {
            // A file: walk down the layer's folders until the file shows.
            // A file: the last view on the way down to it.
            let Some(layer) = self.layer_of[index] else {
                return ROOT_VIEW.to_string();
            };
            let (crumbs, _) = self.folder_crumbs(layer, &node.id);
            return crumbs
                .last()
                .map_or_else(|| format!("layer:{}", layer.id), |crumb| crumb.id.clone());
        }
        // A symbol is drawn in the view of whatever contains it.
        node.parent.clone().unwrap_or_else(|| ROOT_VIEW.to_string())
    }

    pub fn node_detail(&self, id: &str) -> Option<NodeDetail> {
        let &index = self.by_id.get(id)?;
        let neighbor = |other: usize, edge: &Edge| Neighbor {
            id: self.nodes[other].id.clone(),
            name: self.nodes[other].name.clone(),
            kind: self.nodes[other].kind.as_str(),
            path: self.nodes[other].path.clone(),
            edge_kind: edge.kind.as_str(),
            confidence: edge.confidence.as_str(),
            line: edge.line,
            test: self.is_test(other),
        };
        let mut uses = Vec::new();
        let mut used_by = Vec::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if src == index {
                uses.push(neighbor(dst, edge));
            } else if dst == index {
                used_by.push(neighbor(src, edge));
            }
        }
        Some(NodeDetail {
            node: self.nodes[index].clone(),
            layer: self.file_of[index]
                .and_then(|file| self.layer_of[file])
                .map(|l| l.name),
            home_view: self.home_view_of(index),
            opens: (!self.children[index].is_empty()).then(|| id.to_string()),
            test: self.is_test(index),
            uses,
            used_by,
        })
    }

    /// Find nodes by name. Best matches first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        // Lower score = better match.
        let mut scored: Vec<(u8, usize, usize)> = Vec::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if node.kind == NodeKind::Module {
                continue;
            }
            let name = node.name.to_lowercase();
            let score = if name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) {
                2
            } else if node.id.to_lowercase().contains(&query) {
                3
            } else {
                continue;
            };
            scored.push((score, node.name.len(), index));
        }
        scored.sort_by(|a, b| {
            a.cmp(b)
                .then_with(|| self.nodes[a.2].id.cmp(&self.nodes[b.2].id))
        });
        scored
            .into_iter()
            .take(limit)
            .map(|(_, _, index)| {
                let node = &self.nodes[index];
                SearchHit {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    kind: node.kind.as_str(),
                    subkind: node.subkind.clone(),
                    path: node.path.clone(),
                    line: node.start_line,
                    home_view: self.home_view_of(index),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
