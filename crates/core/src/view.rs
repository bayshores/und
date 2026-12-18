//! Turns the stored graph into small pictures ("views") for the map.
//!
//! A big project has thousands of nodes. Drawing them all at once is
//! unreadable, so the map shows one level at a time:
//!
//!   project -> layers -> folders -> files -> functions and classes
//!
//! Each view lists the things directly inside one container, plus arrows
//! that add up all the connections between them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;

use crate::layout::layered_layout_below;
use crate::manifest::is_readme;
use crate::model::{Confidence, Edge, EdgeKind, Graph, GroupName, Node, NodeKind};
use crate::name_match::{NameMatch, TypedWord};
use crate::parts::{find_parts, Part, PartFile, PartKind, TEST_PART};
use crate::tour::{plain_name, FileLinks};

mod groups;
use groups::{group_files, FileGroup, GROUP_LIMIT};

/// A layer view with this many files or fewer shows the files directly.
/// Above it, files are grouped by folder.
const FLAT_LIMIT: usize = GROUP_LIMIT;

/// The id of the top view.
pub const ROOT_VIEW: &str = "root";

/// At most this many boxes for places outside a view, in each row. A
/// narrow view has fewer.
const OUTSIDE_LIMIT: usize = 6;

/// How far the rows of places outside a view are from its boxes, in rows.
const OUTSIDE_GAP: f64 = 1.5;

/// The space between two boxes of such a row, in box widths.
const OUTSIDE_SPACE: f64 = 0.4;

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
    /// Adjacency list: node index -> indices into `edges` ending at this node (`dst`).
    pub in_edges: Vec<Vec<usize>>,
    /// Adjacency list: node index -> indices into `edges` starting at this node (`src`).
    pub out_edges: Vec<Vec<usize>>,
    /// Node number -> number of the file it is (or is inside).
    pub(crate) file_of: Vec<Option<usize>>,
    /// The parts of the project: the boxes of its top view. See `parts.rs`.
    pub(crate) parts: Vec<Part>,
    /// Node number -> the number of its part (set for file nodes only).
    part_number: Vec<Option<usize>>,
    /// Node number -> how many other things use it, not counting tests.
    /// The box on the map and the "Used by" list of the panel both show
    /// this number.
    pub(crate) users: Vec<usize>,
    /// Part id -> its files, sorted by path.
    layer_files: HashMap<String, Vec<usize>>,
    /// The files where the program starts. See `route.rs`.
    pub(crate) entries: OnceLock<Vec<usize>>,
    /// File node number -> the nodes inside that file, the file included.
    /// Made the first time a view asks (`nodes_in_files`).
    file_nodes: OnceLock<HashMap<usize, Vec<usize>>>,
    /// `file_links().1`, kept for the views of tests, which ask it for
    /// every folder.
    file_uses: OnceLock<FileLinks>,
    /// (part id, folder) -> what its view shows. Worked out once each.
    listings: Mutex<HashMap<(String, String), Arc<LayerListing>>>,
    /// Names an AI gave to groups of files, by group key.
    group_names: BTreeMap<String, GroupName>,
    /// Folder -> the first paragraph of its README. See `manifest.rs`.
    pub(crate) readmes: BTreeMap<String, String>,
    /// Data a module or class keeps in memory (`NodeKind::Data`), held
    /// apart from `nodes`: no view, tour, quiz, summary, layout or export
    /// shows data yet, so finding it must not change them.
    data: Vec<Node>,
    /// The `reads` and `writes` edges from functions to `data`.
    data_edges: Vec<Edge>,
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
    /// For a place outside the view: the view to open when following this link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goes_to: Option<String>,
    /// For a place outside the view: the exact target node id to focus inside `goes_to`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_node: Option<String>,
    /// `true` for a group of files whose name and description an AI wrote.
    #[serde(skip_serializing_if = "is_false")]
    pub named_by_ai: bool,
}

fn is_false(value: &bool) -> bool {
    !value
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
    /// Places outside the view that it is linked with, as boxes of kind
    /// `outside`: those that use it in a row above, those it uses in a row
    /// below. The boxes of `nodes` keep their places.
    pub outside: Vec<ViewNode>,
    /// The lines between `outside` and `nodes`.
    pub outside_edges: Vec<ViewEdge>,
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
    /// The view of the map where this neighbor lives.
    pub home_view: String,
    /// `true` when the neighbor is a test. Tests have lists of their own.
    pub test: bool,
}

/// Everything the side panel shows about one node.
#[derive(Debug, Clone, Serialize)]
pub struct NodeDetail {
    #[serde(flatten)]
    pub node: Node,
    /// The name of the part it is in.
    pub layer: Option<String>,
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
    /// `true` when an AI named this group of files.
    named_by_ai: bool,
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
    /// Every node `member` can place, and maybe more; `None` for any node.
    /// With it a view looks only at the links of these nodes, not at every
    /// link of the map: a map has thousands of views (`all_views`).
    inside: Option<Vec<usize>>,
}

/// A part of the project is listed for an AI with this many of its files.
const PART_FILES_LISTED: usize = 20;

/// The key under which an AI's name for a part is kept.
fn part_key(part: &Part) -> String {
    format!("part:{}", part.id)
}

/// A group of files on the map, for asking an AI to name it.
pub(crate) struct GroupInfo {
    /// Made from its files: see `group_key`.
    pub key: String,
    /// The view that shows it, in words: "Core / src".
    pub place: String,
    /// The id of that view. Groups of one view need different names.
    pub view: String,
    /// What its box says now.
    pub label: String,
    /// Its files, the most linked first.
    pub files: Vec<usize>,
    /// `true` when an AI named it already.
    pub named: bool,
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
        let Graph {
            nodes,
            edges,
            group_names,
            manifests,
            readmes,
        } = graph;
        let (data, mut nodes): (Vec<Node>, Vec<Node>) = nodes
            .into_iter()
            .partition(|node| node.kind == NodeKind::Data);
        let data_ids: HashSet<&str> = data.iter().map(|node| node.id.as_str()).collect();
        // Only edges targeting in-memory `NodeKind::Data` nodes partition into
        // `data_edges`. `EdgeKind::Reads`/`EdgeKind::Writes` targeting structured
        // dataset files (`NodeKind::File` with `subkind = "dataset"`) stay in
        // `edges` so callers like `layout_notebook` and `layout_general` see them.
        let (data_edges, edges): (Vec<Edge>, Vec<Edge>) = edges
            .into_iter()
            .partition(|edge| data_ids.contains(edge.dst.as_str()));
        let data_edges: Vec<Edge> = data_edges
            .into_iter()
            .filter(|edge| edge.kind != EdgeKind::Contains)
            .collect();
        // A README says what its folder is: its first sentence is what the
        // README's box and panel say about it.
        for node in &mut nodes {
            if node.kind != NodeKind::Document || node.doc.is_some() || !is_readme(&node.id) {
                continue;
            }
            let folder = node
                .id
                .rsplit_once('/')
                .map_or(String::new(), |(folder, _)| format!("{folder}/"));
            if let Some(paragraph) = readmes.get(&folder) {
                node.doc = Some(crate::manifest::first_sentence(paragraph).to_string());
            }
        }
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
        let mut file_list = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            if is_file(node) {
                file_of[index] = Some(index);
                file_list.push(index);
            } else if let Some(path) = &node.path {
                file_of[index] = by_id.get(path).copied();
            }
        }
        let part_files: Vec<PartFile> = file_list
            .iter()
            .map(|&index| PartFile {
                path: &nodes[index].id,
                kind: nodes[index].kind,
                language: nodes[index].subkind.as_deref(),
            })
            .collect();
        let (mut parts, numbers) = find_parts(&part_files, &manifests, &readmes);
        // Names an AI gave to parts (`und enrich`), kept by the part's id.
        for part in &mut parts {
            if let Some(named) = group_names.get(&part_key(part)) {
                part.name = named.name.clone();
                if let Some(about) = &named.about {
                    part.description = about.clone();
                }
                part.named_by_ai = true;
            }
        }
        let mut part_number = vec![None; nodes.len()];
        for (&index, number) in file_list.iter().zip(numbers) {
            part_number[index] = Some(number);
        }

        let mut kept_edges = Vec::new();
        let mut edge_ends = Vec::new();
        let mut in_edges = vec![Vec::new(); nodes.len()];
        let mut out_edges = vec![Vec::new(); nodes.len()];
        for edge in edges {
            if edge.kind == EdgeKind::Contains {
                continue;
            }
            let (Some(&src), Some(&dst)) = (by_id.get(&edge.src), by_id.get(&edge.dst)) else {
                continue;
            };
            let edge_idx = kept_edges.len();
            out_edges[src].push(edge_idx);
            in_edges[dst].push(edge_idx);
            edge_ends.push((src, dst));
            kept_edges.push(edge);
        }

        let is_test = |index: usize| {
            file_of[index]
                .and_then(|file| part_number[file])
                .is_some_and(|number| parts[number].id == TEST_PART)
        };
        let mut user_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (edge, &(src, dst)) in kept_edges.iter().zip(&edge_ends) {
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            // Symbol-level users for non-file nodes.
            if file_of[dst] != Some(dst) && (!is_test(src) || is_test(dst)) {
                user_pairs.insert((dst, src));
            }
            // File-level users aggregated across both file imports and symbol edges,
            // so file counts always match visible map arrows and panel lists.
            if let (Some(src_file), Some(dst_file)) = (file_of[src], file_of[dst]) {
                if src_file != dst_file && (!is_test(src_file) || is_test(dst_file)) {
                    user_pairs.insert((dst_file, src_file));
                }
            }
        }
        let mut users = vec![0usize; nodes.len()];
        for (dst, _) in user_pairs {
            users[dst] += 1;
        }

        let mut layer_files: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, number) in part_number.iter().enumerate() {
            if let Some(number) = number {
                layer_files
                    .entry(parts[*number].id.clone())
                    .or_default()
                    .push(index);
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
            in_edges,
            out_edges,
            file_of,
            parts,
            part_number,
            users,
            layer_files,
            entries: OnceLock::new(),
            file_nodes: OnceLock::new(),
            file_uses: OnceLock::new(),
            listings: Mutex::new(HashMap::new()),
            group_names,
            readmes,
            data,
            data_edges,
        }
    }

    /// Data that modules and classes keep in memory. Not part of
    /// `nodes()`: no view shows it yet.
    pub fn data_nodes(&self) -> &[Node] {
        &self.data
    }

    /// The `reads` and `writes` edges from functions to `data_nodes()`.
    pub fn data_edges(&self) -> &[Edge] {
        &self.data_edges
    }

    /// `node_detail` for a piece of data: where it is, and which functions
    /// read or change it.
    fn data_detail(&self, id: &str) -> Option<NodeDetail> {
        let node = self.data.iter().find(|node| node.id == id)?;
        let file = node
            .path
            .as_ref()
            .and_then(|path| self.by_id.get(path).copied());
        let mut used_by: Vec<Neighbor> = self
            .data_edges
            .iter()
            .filter(|edge| edge.dst == id)
            .filter_map(|edge| {
                let &src = self.by_id.get(&edge.src)?;
                Some(Neighbor {
                    id: self.nodes[src].id.clone(),
                    name: self.nodes[src].name.clone(),
                    kind: self.nodes[src].kind.as_str(),
                    path: self.nodes[src].path.clone(),
                    edge_kind: edge.kind.as_str(),
                    confidence: edge.confidence.as_str(),
                    line: edge.line,
                    home_view: self.home_view_of(src),
                    test: self.is_test(src),
                })
            })
            .collect();
        used_by.sort_by(|a, b| a.id.cmp(&b.id).then(a.edge_kind.cmp(b.edge_kind)));
        Some(NodeDetail {
            node: node.clone(),
            layer: file
                .and_then(|file| self.layer_of(file))
                .map(|l| l.name.clone()),
            home_view: file.map_or_else(String::new, |file| self.home_view_of(file)),
            opens: None,
            test: file.is_some_and(|file| self.is_test(file)),
            uses: Vec::new(),
            used_by,
        })
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The hash of the own lines of a function or class (see
    /// `body_hash`), or `None` when it is not known: for a node that is
    /// neither, and for a map saved before the hash existed. Not known
    /// is never the same as changed.
    pub fn body_hash(&self, node: usize) -> Option<&str> {
        self.nodes.get(node)?.body_hash.as_deref()
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    pub fn edge_ends(&self) -> &[(usize, usize)] {
        &self.edge_ends
    }

    pub fn file_of(&self, index: usize) -> Option<usize> {
        self.file_of.get(index).copied().flatten()
    }

    pub fn node_index(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    pub fn home_view(&self, id: &str) -> Option<String> {
        self.by_id.get(id).map(|&idx| self.home_view_of(idx))
    }

    /// The unified "Starts here" entry files shared by Overview and Map:
    /// program entries first, falling back to all entries only when a project
    /// has no program parts.
    pub fn program_entry_files(&self) -> Vec<usize> {
        let entries = self.entry_files();
        let programs: Vec<usize> = entries
            .iter()
            .copied()
            .filter(|&file| {
                self.layer_of(file)
                    .is_some_and(|part| part.kind.is_program())
            })
            .collect();
        if programs.is_empty() {
            entries.to_vec()
        } else {
            programs
        }
    }

    /// The part of a file. `None` for a node that is not a file.
    pub(crate) fn layer_of(&self, file: usize) -> Option<&Part> {
        self.part_number[file].map(|number| &self.parts[number])
    }

    /// The number of a file's part: its place in `parts()`. `None` for a
    /// node that is not a file.
    pub fn part_number_of(&self, file: usize) -> Option<usize> {
        self.part_number.get(file).copied().flatten()
    }

    /// The files of part number `part` (its place in `parts()`), as node
    /// indices sorted by path. Empty for a number that is not a part.
    pub fn files_of_part(&self, part: usize) -> &[usize] {
        self.parts
            .get(part)
            .map_or(&[], |part| self.files_in_layer(part))
    }

    /// The functions, methods and classes of a file, as node indices in
    /// source order: a class comes before the methods inside it. Empty for
    /// a node that is not a file.
    pub fn symbols_of_file(&self, file: usize) -> Vec<usize> {
        let mut found = Vec::new();
        if self.file_of(file) != Some(file) {
            return found;
        }
        // The children of each node are sorted by their first line, so
        // visiting each child before the next one keeps source order.
        let mut stack: Vec<usize> = self.children[file].iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            found.push(node);
            stack.extend(self.children[node].iter().rev().copied());
        }
        found
    }

    /// The part with this id.
    pub(crate) fn part_by_id(&self, id: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.id == id)
    }

    /// `true` when the node is a test file or sits inside one.
    pub(crate) fn is_test(&self, index: usize) -> bool {
        self.file_of[index]
            .and_then(|file| self.layer_of(file))
            .is_some_and(|layer| layer.id == TEST_PART)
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

    /// `view`, made by looking at every link of the map, as before views
    /// looked only at the links of their own nodes. For the test that
    /// both give the same.
    #[cfg(test)]
    fn view_reading_every_link(&self, id: &str) -> Option<View> {
        self.frame(id).map(|mut frame| {
            frame.inside = None;
            self.finish_view(frame)
        })
    }

    /// Every view that can be reached from the top one. For the test
    /// above.
    #[cfg(test)]
    fn all_views(&self) -> BTreeMap<String, View> {
        let mut views = BTreeMap::new();
        let mut todo = std::collections::VecDeque::from([ROOT_VIEW.to_string()]);
        while let Some(id) = todo.pop_front() {
            if views.contains_key(&id) {
                continue;
            }
            let Some(view) = self.view(&id) else { continue };
            todo.extend(view.nodes.iter().filter_map(|node| node.opens.clone()));
            views.insert(id, view);
        }
        views
    }

    /// The boxes of the view with this id, before they are laid out.
    fn frame(&self, id: &str) -> Option<Frame<'_>> {
        if id == ROOT_VIEW {
            return Some(self.root_frame());
        }
        if let Some(rest) = id.strip_prefix("layer:") {
            let (layer_id, prefix) = rest.split_once('|').unwrap_or((rest, ""));
            return Some(self.layer_frame(self.part_by_id(layer_id)?, prefix));
        }
        if let Some(rest) = id.strip_prefix("group:") {
            let (layer_id, anchor) = rest.split_once('|')?;
            return self.group_frame(self.part_by_id(layer_id)?, anchor);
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
    pub(crate) fn files_in_layer(&self, layer: &Part) -> &[usize] {
        self.layer_files.get(&layer.id).map_or(&[], Vec::as_slice)
    }

    fn root_frame(&self) -> Frame<'_> {
        let mut children = Vec::new();
        let mut child_of_layer: HashMap<&str, usize> = HashMap::new();
        for layer in &self.parts {
            let count = self.files_in_layer(layer).len();
            if count == 0 {
                continue;
            }
            child_of_layer.insert(layer.id.as_str(), children.len());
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
                named_by_ai: layer.named_by_ai,
            });
        }
        Frame {
            id: ROOT_VIEW.to_string(),
            title: "Project".to_string(),
            description: Some(
                "The parts of this project. Open a part to see its files.".to_string(),
            ),
            breadcrumb: vec![Crumb {
                id: ROOT_VIEW.to_string(),
                label: "Project".to_string(),
            }],
            children,
            member: Box::new(move |node: usize| {
                let layer = self.layer_of(self.file_of[node]?)?;
                child_of_layer.get(layer.id.as_str()).copied()
            }),
            inside: None,
        }
    }

    /// Work out what the layer view of the folder `base` shows.
    ///
    /// A level that would teach nothing is skipped: a folder that holds
    /// only one sub-folder, or one where a single sub-folder holds four
    /// fifths of the files and at most three other boxes are left. Then
    /// that sub-folder's contents are shown in place, with the few other
    /// boxes beside them.
    fn layer_listing(&self, layer: &Part, base: &str) -> Arc<LayerListing> {
        let key = (layer.id.clone(), base.to_string());
        let mut known = self
            .listings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        known
            .entry(key)
            .or_insert_with(|| Arc::new(self.make_listing(layer, base)))
            .clone()
    }

    fn make_listing(&self, layer: &Part, base: &str) -> LayerListing {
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

        // Show where the tests are even when there are only a few.
        let split_tests = layer.id == TEST_PART
            && base.is_empty()
            && layer.folder.is_empty()
            && all.len() <= FLAT_LIMIT;
        let (mut folders, mut files) = loop {
            if all.len() <= FLAT_LIMIT && !split_tests {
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
            if split_tests {
                break (folders.into_iter().collect(), files);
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
    fn group_id(&self, layer: &Part, group: &FileGroup) -> String {
        format!("group:{}|{}", layer.id, self.nodes[group.anchor].id)
    }

    /// The key of a group: made from its files, so a name an AI gave it
    /// is dropped when a file joins or leaves.
    fn group_key(&self, group: &FileGroup) -> String {
        let mut paths: Vec<&str> = group
            .members
            .iter()
            .map(|&file| self.nodes[file].id.as_str())
            .collect();
        paths.sort_unstable();
        blake3::hash(paths.join("\n").as_bytes()).to_hex()[..16].to_string()
    }

    /// Every group of files on the map that can get a name, in the order
    /// of the views that show them.
    pub(crate) fn all_groups(&self) -> Vec<GroupInfo> {
        let mut found = Vec::new();
        // The programs of the project first, with their most used files.
        for part in &self.parts {
            if !part.kind.is_program() && part.kind != PartKind::Extras {
                continue;
            }
            let mut files: Vec<usize> = self
                .files_in_layer(part)
                .iter()
                .copied()
                .filter(|&file| self.nodes[file].kind == NodeKind::File)
                .collect();
            if files.is_empty() {
                continue;
            }
            files.sort_by_key(|&file| std::cmp::Reverse(self.users[file]));
            files.truncate(PART_FILES_LISTED);
            found.push(GroupInfo {
                key: part_key(part),
                place: "The whole project".to_string(),
                view: ROOT_VIEW.to_string(),
                label: part.name.clone(),
                files,
                named: part.named_by_ai,
            });
        }
        for layer in &self.parts {
            if self.files_in_layer(layer).is_empty() {
                continue;
            }
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut todo = vec![String::new()];
            while let Some(base) = todo.pop() {
                if !seen.insert(base.clone()) {
                    continue;
                }
                let listing = self.layer_listing(layer, &base);
                let place = if listing.prefix.is_empty() {
                    layer.name.to_string()
                } else {
                    format!("{} / {}", layer.name, listing.prefix.trim_end_matches('/'))
                };
                for group in listing.groups.iter().filter(|group| !group.loose) {
                    found.push(GroupInfo {
                        key: self.group_key(group),
                        place: place.clone(),
                        view: format!("layer:{}|{}", layer.id, base),
                        label: self.group_label(&listing, group),
                        files: group.members.clone(),
                        named: self.group_name(group).is_some(),
                    });
                }
                // Deeper folders after this one, in name order.
                todo.extend(
                    listing
                        .folders
                        .iter()
                        .rev()
                        .map(|(folder, _)| folder.clone()),
                );
            }
        }
        found
    }

    /// The name an AI gave a group, if it has one. Groups of files left on
    /// their own get none.
    fn group_name(&self, group: &FileGroup) -> Option<&GroupName> {
        if group.loose {
            return None;
        }
        self.group_names.get(&self.group_key(group))
    }

    /// The words on the box of a group: its AI name, or "transcript.rs + 8".
    fn group_label(&self, listing: &LayerListing, group: &FileGroup) -> String {
        if let Some(named) = self.group_name(group) {
            return named.name.clone();
        }
        if group.loose {
            // Several such boxes are told apart by the names they hold.
            let parts = listing.groups.iter().filter(|group| group.loose).count();
            if parts > 1 {
                let name = |file: usize| listing.label_of(&self.nodes[file].id).to_string();
                let last = *group.members.last().expect("a group has files");
                return format!("{} to {}", name(group.members[0]), name(last));
            }
            return format!("{} other files", group.members.len());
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
            return "Files with few or no links to the other files here.".to_string();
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
    fn group_child(&self, layer: &Part, listing: &LayerListing, group: &FileGroup) -> Child {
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
            description: self
                .group_name(group)
                .and_then(|named| named.about.clone())
                .or_else(|| Some(self.group_text(listing, group))),
            members,
            named_by_ai: self.group_name(group).is_some(),
        }
    }

    /// What a folder box says. A folder of tests says which program its
    /// tests check (the box already shows how many files it holds). Other
    /// folders: the first sentence of the folder's own README. Else the
    /// files it holds, the biggest first.
    fn folder_text(
        &self,
        folder: &str,
        mut files: Vec<usize>,
        test_uses: Option<&FileLinks>,
    ) -> String {
        match test_uses {
            // A README beside tests describes the program, not its tests.
            Some(uses) => {
                if let Some(part) = self.program_checked(&files, uses) {
                    return format!("Checks the {}.", plain_name(part));
                }
            }
            None => {
                if let Some(readme) = self.readmes.get(folder) {
                    return crate::manifest::first_sentence(readme).to_string();
                }
            }
        }
        files.sort_by_key(|&file| {
            (
                std::cmp::Reverse(self.children[file].len()),
                self.nodes[file].name.clone(),
            )
        });
        let names: Vec<&str> = files
            .iter()
            .take(3)
            .map(|&file| self.nodes[file].name.as_str())
            .collect();
        let more = files.len().saturating_sub(names.len());
        match (names.as_slice(), more) {
            ([], _) => "An empty folder.".to_string(),
            ([one], 0) => format!("Holds {one}."),
            (names, 0) => format!(
                "Holds {} and {}.",
                names[..names.len() - 1].join(", "),
                names[names.len() - 1]
            ),
            (names, more) => format!(
                "Holds {} and {more} more file{}.",
                names.join(", "),
                if more == 1 { "" } else { "s" }
            ),
        }
    }

    fn layer_frame(&self, layer: &Part, prefix: &str) -> Frame<'_> {
        let listing = self.layer_listing(layer, prefix);
        let mut children = Vec::new();
        // File node number -> child number.
        let mut child_of_file: HashMap<usize, usize> = HashMap::new();

        let test_uses =
            (layer.id == TEST_PART && !listing.folders.is_empty()).then(|| self.file_uses());
        for (folder, count) in &listing.folders {
            let child = children.len();
            let files: Vec<usize> = self
                .files_in_layer(layer)
                .iter()
                .copied()
                .filter(|&file| self.nodes[file].id.starts_with(folder.as_str()))
                .collect();
            child_of_file.extend(files.iter().map(|&file| (file, child)));
            let view_id = format!("layer:{}|{}", layer.id, folder);
            children.push(Child {
                id: view_id.clone(),
                label: listing.label_of(folder).to_string(),
                kind: "folder".to_string(),
                subkind: None,
                weight: *count,
                opens: Some(view_id),
                path: Some(folder.clone()),
                description: Some(self.folder_text(folder, files, test_uses)),
                members: Vec::new(),
                named_by_ai: false,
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
        let mut description = crate::parts::clean_join_sentences(&[&layer.description]);
        if listing.prefix != listing.base {
            // The folder that was skipped is not in the breadcrumb, so say it.
            let shown = format!(
                "Shown here: what is inside {}.",
                &listing.prefix[listing.base.len()..]
            );
            description = crate::parts::clean_join_sentences(&[&description, &shown]);
        }

        Frame {
            id,
            title,
            description: Some(description),
            breadcrumb,
            children,
            inside: Some(self.nodes_in_files(child_of_file.keys().copied())),
            member: Box::new(move |node: usize| child_of_file.get(&self.file_of[node]?).copied()),
        }
    }

    /// The view of the files of one group. `anchor` is the file the group
    /// is named after. When a new scan has put that file in another group,
    /// or in none, the view of where it is now is given instead, with its
    /// own id.
    fn group_frame(&self, layer: &Part, anchor: &str) -> Option<Frame<'_>> {
        let &file = self.by_id.get(anchor)?;
        if self.layer_of(file).map(|l| &l.id) != Some(&layer.id) {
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
        let about = self.group_name(group).and_then(|named| named.about.clone());
        let description = if let Some(about) = about {
            about
        } else if group.loose {
            "Files with few or no links to the files next to them.".to_string()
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
            inside: Some(self.nodes_in_files(child_of_file.keys().copied())),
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
            inside: Some(self.subtree_nodes(container)),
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
    fn folder_crumbs(&self, layer: &Part, path: &str) -> (Vec<Crumb>, String) {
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
        if let Some(layer) = self.file_of[index].and_then(|file| self.layer_of(file)) {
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
            named_by_ai: false,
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
            inside,
        } = frame;
        struct Total {
            count: usize,
            kinds: Vec<&'static str>,
            any_exact: bool,
        }
        let mut totals: BTreeMap<(usize, usize), Total> = BTreeMap::new();
        let mut outside_in = vec![0usize; children.len()];
        let mut outside_out = vec![0usize; children.len()];
        // Edges with one end in the view: (child, other node, edge number,
        // `true` when the other node uses the child).
        let mut crossing: Vec<(usize, usize, usize, bool)> = Vec::new();

        // Membership is asked for many times per node, so remember answers.
        let mut cache: HashMap<usize, Option<usize>> = HashMap::new();
        let mut cached_member = |node: usize| *cache.entry(node).or_insert_with(|| member(node));

        // Only a link with an end in the view counts, so the links of the
        // nodes inside are enough, taken in the order of the map.
        let numbers: Vec<usize> = match inside {
            Some(inside) => {
                let mut numbers: Vec<usize> = inside
                    .iter()
                    .flat_map(|&node| self.in_edges[node].iter().chain(&self.out_edges[node]))
                    .copied()
                    .collect();
                numbers.sort_unstable();
                numbers.dedup();
                numbers
            }
            None => (0..self.edges.len()).collect(),
        };
        for number in numbers {
            let (edge, &(src, dst)) = (&self.edges[number], &self.edge_ends[number]);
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
                (Some(a), None) => {
                    outside_out[a] += 1;
                    crossing.push((a, dst, number, false));
                }
                (None, Some(b)) => {
                    outside_in[b] += 1;
                    crossing.push((b, src, number, true));
                }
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
        for entry in self.program_entry_files() {
            if let Some(child) = member(entry) {
                starts[child] = true;
            }
        }
        // In the top view, tests, scripts, settings and documents go
        // under the programs.
        let below: Vec<usize> = children
            .iter()
            .enumerate()
            .filter(|(_, child)| {
                child.kind == "layer"
                    && child
                        .id
                        .strip_prefix("layer:")
                        .and_then(|id| self.part_by_id(id))
                        .is_some_and(|part| !part.kind.is_program())
            })
            .map(|(number, _)| number)
            .collect();
        let layout = layered_layout_below(children.len(), &links, &below);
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
        let nodes: Vec<ViewNode> = children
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
                goes_to: None,
                target_node: None,
                named_by_ai: child.named_by_ai,
            })
            .collect();
        let (outside, outside_edges) = self.outside_boxes(&breadcrumb, &nodes, &crossing);

        View {
            id,
            title,
            description,
            breadcrumb,
            nodes,
            edges,
            outside,
            outside_edges,
        }
    }

    /// The places outside a view that it is linked with, and their lines.
    /// A place is the box that holds the other end of a link in the
    /// nearest view above this one: a folder or group next to it, another
    /// layer, or the file a function sits in. `crossing` lists the links:
    /// (box of the view, node outside, edge number, `true` when the node
    /// outside uses the box).
    fn outside_boxes(
        &self,
        breadcrumb: &[Crumb],
        nodes: &[ViewNode],
        crossing: &[(usize, usize, usize, bool)],
    ) -> (Vec<ViewNode>, Vec<ViewEdge>) {
        if crossing.is_empty() || breadcrumb.len() < 2 || nodes.is_empty() {
            return (Vec::new(), Vec::new());
        }
        // The views above, nearest first, each with the view opened from it
        // on the way here. Their boxes are worked out only when needed.
        let above: Vec<(&str, &str)> = breadcrumb
            .windows(2)
            .rev()
            .map(|pair| (pair[0].id.as_str(), pair[1].id.as_str()))
            .collect();
        let mut frames: Vec<Option<Option<Frame<'_>>>> = (0..above.len()).map(|_| None).collect();
        // Node outside -> (view above, its box), or `None` when no view
        // above shows it apart from this view.
        let mut place_of: HashMap<usize, Option<(usize, usize)>> = HashMap::new();

        #[derive(Default)]
        struct Place {
            files: BTreeSet<usize>,
            /// Links from the place into the view, and back out.
            into: usize,
            out_of: usize,
            /// Box of the view -> (place uses box, box uses place).
            links: BTreeMap<usize, Link>,
        }
        #[derive(Default, Clone)]
        struct Link {
            into: usize,
            out_of: usize,
            into_kinds: Vec<&'static str>,
            out_kinds: Vec<&'static str>,
            exact: bool,
        }
        // "Uses 3 boxes here, and 1 box here uses it.": the boxes of the
        // view on each side of a place's lines.
        let outside_words = |links: &BTreeMap<usize, Link>| {
            let uses = links.values().filter(|link| link.into > 0).count();
            let used = links.values().filter(|link| link.out_of > 0).count();
            let boxes = |n: usize| {
                if n == 1 {
                    "1 box".to_string()
                } else {
                    format!("{n} boxes")
                }
            };
            match (uses, used) {
                (n, 0) => format!("Uses {} here.", boxes(n)),
                (0, m) => format!(
                    "{} here {} it.",
                    boxes(m),
                    if m == 1 { "uses" } else { "use" }
                ),
                (n, m) => format!(
                    "Uses {} here, and {} here {} it.",
                    boxes(n),
                    boxes(m),
                    if m == 1 { "uses" } else { "use" }
                ),
            }
        };
        let mut places: BTreeMap<(usize, usize), Place> = BTreeMap::new();
        for &(child, other, number, uses_child) in crossing {
            let found = *place_of.entry(other).or_insert_with(|| {
                for (level, (view_id, opened)) in above.iter().enumerate() {
                    let frame = frames[level].get_or_insert_with(|| self.frame(view_id));
                    let Some(frame) = frame else { continue };
                    if let Some(at) = (frame.member)(other) {
                        // The box this view was opened from holds the node
                        // too: look further up.
                        if frame.children[at].opens.as_deref() != Some(*opened) {
                            return Some((level, at));
                        }
                    }
                }
                None
            });
            let Some(key) = found else { continue };
            let place = places.entry(key).or_default();
            if let Some(file) = self.file_of[other] {
                place.files.insert(file);
            }
            let edge = &self.edges[number];
            let link = place.links.entry(child).or_default();
            let (count, kinds) = if uses_child {
                place.into += 1;
                (&mut link.into, &mut link.into_kinds)
            } else {
                place.out_of += 1;
                (&mut link.out_of, &mut link.out_kinds)
            };
            *count += 1;
            if !kinds.contains(&edge.kind.as_str()) {
                kinds.push(edge.kind.as_str());
            }
            link.exact |= edge.confidence == Confidence::Exact;
        }
        if places.is_empty() {
            return (Vec::new(), Vec::new());
        }

        let top = nodes.iter().map(|n| n.y).fold(f64::INFINITY, f64::min);
        let bottom = nodes.iter().map(|n| n.y).fold(f64::NEG_INFINITY, f64::max);
        // A row is not much wider than the view: one box more than the
        // view has columns, at least 3 and at most `OUTSIDE_LIMIT`.
        let left = nodes.iter().map(|n| n.x).fold(f64::INFINITY, f64::min);
        let right = nodes.iter().map(|n| n.x).fold(f64::NEG_INFINITY, f64::max);
        let columns = ((right - left) / (1.0 + OUTSIDE_SPACE)).round() as usize + 1;
        let limit = (columns + 1).clamp(3, OUTSIDE_LIMIT);
        let mut boxes = Vec::new();
        let mut lines = Vec::new();
        // Users of the view above it, what it uses below.
        for upper in [true, false] {
            let mut band: Vec<(&(usize, usize), &Place)> = places
                .iter()
                .filter(|(_, place)| (place.into >= place.out_of) == upper)
                .collect();
            band.sort_by_key(|((level, at), place)| {
                let label = frames[*level]
                    .as_ref()
                    .and_then(Option::as_ref)
                    .map(|frame| frame.children[*at].label.clone());
                (std::cmp::Reverse(place.files.len()), label)
            });
            // At most six boxes: past that, the smallest share one.
            let kept = if band.len() > limit {
                limit - 1
            } else {
                band.len()
            };
            let y = if upper {
                top - OUTSIDE_GAP
            } else {
                bottom + OUTSIDE_GAP
            };
            let mut row: Vec<(ViewNode, BTreeMap<usize, Link>)> = Vec::new();
            for ((level, at), place) in &band[..kept] {
                let frame = frames[*level]
                    .as_ref()
                    .and_then(Option::as_ref)
                    .expect("worked out above");
                let child = &frame.children[*at];
                // Resolve outside links to the exact target file view + node id
                // rather than bouncing back to `root`.
                let (goes_to, target_node) = if place.files.len() == 1 {
                    let target_file = *place.files.iter().next().expect("checked len == 1");
                    (
                        Some(self.home_view_of(target_file)),
                        Some(self.nodes[target_file].id.clone()),
                    )
                } else if let Some(&rep_file) = place.files.iter().next() {
                    let view_target = child
                        .opens
                        .clone()
                        .unwrap_or_else(|| self.home_view_of(rep_file));
                    (Some(view_target), Some(self.nodes[rep_file].id.clone()))
                } else {
                    let view_target = child.opens.clone().or_else(|| {
                        let parent_view = above[*level].0;
                        (parent_view != ROOT_VIEW).then(|| parent_view.to_string())
                    });
                    (view_target, Some(child.id.clone()))
                };
                // The first sentence shows on the box when zoomed in. It
                // counts the boxes on each side, as the arrows point.
                let description = outside_words(&place.links);
                row.push((
                    self.outside_node(
                        format!("outside:{}", child.id),
                        child.label.clone(),
                        Some(child.kind.clone()),
                        place.files.len(),
                        description,
                        goes_to,
                        target_node,
                        y,
                    ),
                    place.links.clone(),
                ));
            }
            if band.len() > kept {
                let rest = &band[kept..];
                let names: Vec<String> = rest
                    .iter()
                    .take(3)
                    .map(|((level, at), _)| {
                        frames[*level]
                            .as_ref()
                            .and_then(Option::as_ref)
                            .expect("worked out above")
                            .children[*at]
                            .label
                            .clone()
                    })
                    .collect();
                let more = rest.len() - names.len();
                let named = if more > 0 {
                    format!("{} and {more} more.", names.join(", "))
                } else {
                    format!("{}.", names.join(", "))
                };
                let mut links: BTreeMap<usize, Link> = BTreeMap::new();
                let mut files = BTreeSet::new();
                for (_, place) in rest {
                    files.extend(place.files.iter().copied());
                    for (&child, link) in &place.links {
                        let sum = links.entry(child).or_default();
                        sum.into += link.into;
                        sum.out_of += link.out_of;
                        sum.exact |= link.exact;
                        for kind in &link.into_kinds {
                            if !sum.into_kinds.contains(kind) {
                                sum.into_kinds.push(kind);
                            }
                        }
                        for kind in &link.out_kinds {
                            if !sum.out_kinds.contains(kind) {
                                sum.out_kinds.push(kind);
                            }
                        }
                    }
                }
                let description = format!("{} {named}", outside_words(&links));
                let id = format!("outside:other-{}", if upper { "above" } else { "below" });
                row.push((
                    self.outside_node(
                        id,
                        format!("{} other places", rest.len()),
                        None,
                        files.len(),
                        description,
                        None,
                        None,
                        y,
                    ),
                    links,
                ));
            }

            // Each box over (or under) the boxes it is linked with, without
            // two boxes overlapping.
            let wanted: Vec<f64> = row
                .iter()
                .map(|(_, links)| {
                    let weight: usize = links.values().map(|link| link.into + link.out_of).sum();
                    links
                        .iter()
                        .map(|(&child, link)| nodes[child].x * (link.into + link.out_of) as f64)
                        .sum::<f64>()
                        / weight.max(1) as f64
                })
                .collect();
            let mut order: Vec<usize> = (0..row.len()).collect();
            order.sort_by(|&a, &b| wanted[a].total_cmp(&wanted[b]).then(a.cmp(&b)));
            let mut xs = vec![0.0; row.len()];
            let mut last = f64::NEG_INFINITY;
            for &i in &order {
                xs[i] = wanted[i].max(last + 1.0 + OUTSIDE_SPACE);
                last = xs[i];
            }
            // Pushing apart moves boxes right only; move the row back.
            let shift =
                order.iter().map(|&i| xs[i] - wanted[i]).sum::<f64>() / row.len().max(1) as f64;
            for ((mut node, links), x) in row.into_iter().zip(xs) {
                node.x = x - shift;
                for (child, link) in links {
                    let inner = &nodes[child].id;
                    let mut into_kinds = link.into_kinds.clone();
                    let mut out_kinds = link.out_kinds.clone();
                    into_kinds.sort_unstable();
                    out_kinds.sort_unstable();
                    // The stronger direction is the line's own.
                    let (src, dst, count, back_count, kinds, back_kinds) =
                        if link.into >= link.out_of {
                            (
                                node.id.clone(),
                                inner.clone(),
                                link.into,
                                link.out_of,
                                into_kinds,
                                out_kinds,
                            )
                        } else {
                            (
                                inner.clone(),
                                node.id.clone(),
                                link.out_of,
                                link.into,
                                out_kinds,
                                into_kinds,
                            )
                        };
                    lines.push(ViewEdge {
                        src,
                        dst,
                        count,
                        back_count,
                        kinds,
                        back_kinds,
                        inferred_only: !link.exact,
                        implied: false,
                        points: Vec::new(),
                    });
                }
                boxes.push(node);
            }
        }
        (boxes, lines)
    }

    /// A box for a place outside the view.
    #[allow(clippy::too_many_arguments)]
    fn outside_node(
        &self,
        id: String,
        label: String,
        subkind: Option<String>,
        files: usize,
        description: String,
        goes_to: Option<String>,
        target_node: Option<String>,
        y: f64,
    ) -> ViewNode {
        ViewNode {
            id,
            label,
            kind: "outside".to_string(),
            subkind,
            weight: files,
            opens: None,
            path: None,
            description: Some(description),
            outside_in: 0,
            outside_out: 0,
            used_by: 0,
            uses: 0,
            users: 0,
            starts: false,
            x: 0.0,
            y,
            members: Vec::new(),
            goes_to,
            target_node,
            named_by_ai: false,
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
            let Some(layer) = self.layer_of(index) else {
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

    /// For every source file, the files it uses (`file_links`), worked
    /// out once.
    fn file_uses(&self) -> &FileLinks {
        self.file_uses.get_or_init(|| self.file_links().1)
    }

    /// Every node inside the files `files`, the files included.
    fn nodes_in_files(&self, files: impl Iterator<Item = usize>) -> Vec<usize> {
        let by_file = self.file_nodes.get_or_init(|| {
            let mut by_file: HashMap<usize, Vec<usize>> = HashMap::new();
            for (node, file) in self.file_of.iter().enumerate() {
                if let Some(file) = file {
                    by_file.entry(*file).or_default().push(node);
                }
            }
            by_file
        });
        files
            .flat_map(|file| by_file.get(&file).into_iter().flatten().copied())
            .collect()
    }

    /// Collect `root` and every descendant node inside it.
    pub(crate) fn subtree_nodes(&self, root: usize) -> Vec<usize> {
        let mut all = vec![root];
        let mut i = 0;
        while i < all.len() {
            let cur = all[i];
            all.extend_from_slice(&self.children[cur]);
            i += 1;
        }
        all
    }

    pub fn node_detail(&self, id: &str) -> Option<NodeDetail> {
        let Some(&index) = self.by_id.get(id) else {
            return self.data_detail(id);
        };
        let neighbor = |other: usize, edge: &Edge| Neighbor {
            id: self.nodes[other].id.clone(),
            name: self.nodes[other].name.clone(),
            kind: self.nodes[other].kind.as_str(),
            path: self.nodes[other].path.clone(),
            edge_kind: edge.kind.as_str(),
            confidence: edge.confidence.as_str(),
            line: edge.line,
            home_view: self.home_view_of(other),
            test: self.is_test(other),
        };
        let mut uses = Vec::new();
        let mut used_by = Vec::new();
        if self.file_of[index] == Some(index) {
            // For file nodes, aggregate both direct file edges and descendant
            // symbol edges (calls, renders, requests, inheritance) so panel
            // counts always match the visible arrows on the map.
            let better = |candidate: &Edge, existing: &Edge| -> bool {
                (candidate.confidence, candidate.line.unwrap_or(u32::MAX))
                    < (existing.confidence, existing.line.unwrap_or(u32::MAX))
            };
            let mut out_files: BTreeMap<(usize, bool), usize> = BTreeMap::new();
            let mut in_files: BTreeMap<(usize, bool), usize> = BTreeMap::new();
            for node in self.subtree_nodes(index) {
                for &edge_idx in &self.out_edges[node] {
                    let edge = &self.edges[edge_idx];
                    let dst = self.edge_ends[edge_idx].1;
                    let is_tested_by = edge.kind == EdgeKind::TestedBy;
                    let target = if is_tested_by {
                        dst
                    } else {
                        self.file_of[dst].unwrap_or(dst)
                    };
                    if target == index {
                        continue;
                    }
                    let key = (target, is_tested_by);
                    match out_files.get(&key) {
                        Some(&prev) if !better(edge, &self.edges[prev]) => {}
                        _ => {
                            out_files.insert(key, edge_idx);
                        }
                    }
                }
                for &edge_idx in &self.in_edges[node] {
                    let edge = &self.edges[edge_idx];
                    let src = self.edge_ends[edge_idx].0;
                    let is_tested_by = edge.kind == EdgeKind::TestedBy;
                    let source = if is_tested_by {
                        src
                    } else {
                        self.file_of[src].unwrap_or(src)
                    };
                    if source == index {
                        continue;
                    }
                    let key = (source, is_tested_by);
                    match in_files.get(&key) {
                        Some(&prev) if !better(edge, &self.edges[prev]) => {}
                        _ => {
                            in_files.insert(key, edge_idx);
                        }
                    }
                }
            }
            for ((target, _), edge_idx) in out_files {
                uses.push(neighbor(target, &self.edges[edge_idx]));
            }
            for ((source, _), edge_idx) in in_files {
                used_by.push(neighbor(source, &self.edges[edge_idx]));
            }
            uses.sort_by(|a, b| a.id.cmp(&b.id).then(a.edge_kind.cmp(b.edge_kind)));
            used_by.sort_by(|a, b| a.id.cmp(&b.id).then(a.edge_kind.cmp(b.edge_kind)));
        } else {
            for &edge_idx in &self.out_edges[index] {
                let dst = self.edge_ends[edge_idx].1;
                uses.push(neighbor(dst, &self.edges[edge_idx]));
            }
            for &edge_idx in &self.in_edges[index] {
                let src = self.edge_ends[edge_idx].0;
                used_by.push(neighbor(src, &self.edges[edge_idx]));
            }
        }
        Some(NodeDetail {
            node: self.nodes[index].clone(),
            layer: self.file_of[index]
                .and_then(|file| self.layer_of(file))
                .map(|l| l.name.clone()),
            home_view: self.home_view_of(index),
            opens: (!self.children[index].is_empty()).then(|| id.to_string()),
            test: self.is_test(index),
            uses,
            used_by,
        })
    }

    /// Find nodes by name. Best matches first: the exact name, then names
    /// that start with the typed word, names that contain it, ids (paths)
    /// that contain it, and last the names that are only close to it (see
    /// `name_match`), so a typing mistake still finds the name.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let mut typed = TypedWord::new(query);
        if typed.is_empty() {
            return Vec::new();
        }
        // Lower score = better match.
        let mut scored: Vec<(u8, usize, usize)> = Vec::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if node.kind == NodeKind::Module {
                continue;
            }
            let name = node.name.to_lowercase();
            let score = match typed.rank(&name) {
                Some(NameMatch::Exact) => 0,
                Some(NameMatch::Start) => 1,
                Some(NameMatch::Inside) => 2,
                // A full match in the id (the path) comes before a name
                // that is only close to the typed word.
                _ if node.id.to_lowercase().contains(typed.as_str()) => 3,
                Some(NameMatch::Close(far)) => 4_u8.saturating_add(far),
                None => continue,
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
