//! The Stack: the project drawn as a building.
//!
//! A floor is the job a group of files does (the same four groups as the
//! shelves of `layout_territory`). A block is one file: a wide block has
//! many lines of code, a tall block is used by many other files. The place
//! of a block along its floor says how many steps the file is from the
//! start of the program (`GraphIndex::steps_from_start`): every floor is
//! cut into the same bands, one band per number of steps.
//!
//! This file places the blocks and holds the math that turns a place in
//! the building into a place on screen. It draws nothing. The layout is a
//! port of `docs/und-stack-scene.js`, which draws the design boards.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::layout_territory::{render_degrees, shelf_of_file, ShelfKind};
use crate::parts::PartKind;
use crate::plain::plain_role_for_file;
use crate::route::Reach;
use crate::view::GraphIndex;

/// How far one floor is above the next.
pub const FLOOR_GAP: f32 = 165.0;
/// How thick the plate of a floor is.
pub const SLAB: f32 = 8.0;
/// A scene with more files than this shows one block per folder. A block
/// has 3 faces to draw, so 800 blocks are about 2,400 faces.
pub const MAX_BLOCKS: usize = 800;

/// The four floors, top floor first.
pub const FLOORS: [ShelfKind; 4] = [
    ShelfKind::StartsAndShell,
    ShelfKind::Screens,
    ShelfKind::SharedPieces,
    ShelfKind::DataAndHelpers,
];

const MIN_DEPTH: f32 = 270.0;
/// A building wider than this many times its depth gets deeper instead.
const WIDEST: f32 = 2.6;
const LANE_PAD: f32 = 16.0;
const COL_GAP: f32 = 22.0;
const ROW_GAP: f32 = 20.0;
const EDGE: f32 = 22.0;

/// One file (or one folder of files) of the building.
#[derive(Debug, Clone, Serialize)]
pub struct StackBlock {
    /// The graph id of the file. For a folder: its path, ending in `/`.
    pub id: String,
    pub plain_label: String,
    pub file_label: String,
    /// The number of its band in `StackScene::bands`.
    pub band: usize,
    pub loc: u32,
    /// How many other files use it, not counting tests.
    pub users: usize,
    /// How many files the block stands for: 1 for a file.
    pub files: usize,
    /// The corner nearest the start of the floor, and the size. `x` runs
    /// along the bands, `z` across them. `height` is how far it stands up.
    pub x: f32,
    pub z: f32,
    pub width: f32,
    pub depth: f32,
    pub height: f32,
}

/// One band of every floor: the files a number of steps from the start,
/// or the files no start leads to that are alike in how the code links
/// them (`Reach`).
#[derive(Debug, Clone, Serialize)]
pub struct StackBand {
    /// `None` for the last bands, which hold the files no start leads to.
    pub steps: Option<usize>,
    pub reach: Reach,
    /// "start", "1 step", "2 steps", then "other way in", "further in",
    /// "not linked".
    pub label: String,
    pub x0: f32,
    pub x1: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct StackFloor {
    pub kind: ShelfKind,
    pub title: &'static str,
    /// What puts a file on this floor, in plain words.
    pub means: &'static str,
    /// How high the top of its plate is above the ground.
    pub base_y: f32,
    /// The plate covers the bands that hold blocks: from `x0` to `x1`.
    /// Both are 0 for a floor without blocks.
    pub x0: f32,
    pub x1: f32,
    /// Sorted by column, then by `z`.
    pub blocks: Vec<StackBlock>,
    /// The blocks of each column as a range of `blocks`, columns in order
    /// of `x`. No two columns share an `x`, and no two blocks of a column
    /// share a `z`, which is what makes `paint_order` exact.
    pub columns: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StackScene {
    pub width: f32,
    pub depth: f32,
    pub bands: Vec<StackBand>,
    /// Top floor first, in the order of `FLOORS`.
    pub floors: Vec<StackFloor>,
    /// `true` when there were too many files and a block is a folder.
    pub grouped: bool,
    /// With folders as blocks: how many folder names of a path make the
    /// block's id. `src/ui/a.ts` is in `src/ui/` with 2, in `src/` with 1.
    pub folder_levels: usize,
    /// How many files the blocks stand for, together.
    pub files: usize,
    /// How many of them no start leads to. In a library that is most of
    /// them, and then the bands of steps say little.
    pub no_start: usize,
    /// In the building of the whole project: how many files of the
    /// project are not in it, because they are tests, documents or
    /// settings. `files` and `left_out` together are every file that was
    /// read. 0 in the building of one part or one folder.
    pub left_out: usize,
    /// `O(1)` lookup from block id to `(floor_index, block_index)` in `floors`.
    #[serde(skip)]
    block_index: HashMap<String, (usize, usize)>,
}

impl StackScene {
    /// What the Map's panel says above its list: "21 files", or "950
    /// files in 38 folders" when a block is a folder.
    pub fn files_title(&self) -> String {
        let files = match self.files {
            1 => "1 file".to_string(),
            count => format!("{} files", with_commas(count)),
        };
        if self.grouped {
            format!("{files} in {} folders", with_commas(self.block_count()))
        } else {
            files
        }
    }

    /// "the other 78 of the 177 files are tests, documents and
    /// settings", when the building of the whole project leaves files
    /// out. The second number is the one `Overview::files_line` starts
    /// with, so the Map and the Story name it with the same words.
    pub fn left_out_note(&self) -> Option<String> {
        let all = with_commas(self.files + self.left_out);
        match self.left_out {
            0 => None,
            1 => Some(format!(
                "the other one of the {all} files is a test, a document or a settings file"
            )),
            more => Some(format!(
                "the other {} of the {all} files are tests, documents and settings",
                with_commas(more)
            )),
        }
    }

    /// "no start leads to 847 of the 1,122 files", when that holds for
    /// at least half of them: the person should know that the bands of
    /// steps cover the smaller part of this project.
    pub fn no_start_note(&self) -> Option<String> {
        (self.files > 0 && self.no_start * 2 >= self.files).then(|| {
            format!(
                "no start leads to {} of the {} files",
                with_commas(self.no_start),
                with_commas(self.files)
            )
        })
    }

    /// "no start leads to 847 of these files": `no_start_note` for a
    /// screen that already says how many files there are (the panel
    /// beside a building of folders), so the count is not said twice.
    pub fn no_start_of_these_note(&self) -> Option<String> {
        self.no_start_note().map(|_| {
            format!(
                "no start leads to {} of these files",
                with_commas(self.no_start)
            )
        })
    }

    pub fn block_count(&self) -> usize {
        self.floors.iter().map(|floor| floor.blocks.len()).sum()
    }

    /// How high the building is, from the ground to above the top floor.
    pub fn height(&self) -> f32 {
        let tallest = self.floors[0]
            .blocks
            .iter()
            .map(|block| block.height)
            .fold(0.0, f32::max);
        (FLOORS.len() - 1) as f32 * FLOOR_GAP + tallest.max(70.0)
    }
}

/// What the layout needs to know about one block.
#[derive(Debug, Clone)]
struct Row {
    id: String,
    plain_label: String,
    file_label: String,
    floor: usize,
    /// For a folder: the reach of its nearest file.
    reach: Reach,
    loc: u32,
    users: usize,
    files: usize,
    /// How many of its files no start leads to.
    no_start: usize,
}

/// 1122 as "1,122".
pub(crate) fn with_commas(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The building of the whole project (`part_id` is `None`) or of one of its
/// parts. Tests, documents and settings are left out. With more than
/// `max_blocks` files, a block is a folder.
pub fn build_stack(index: &GraphIndex, part_id: Option<&str>, max_blocks: usize) -> StackScene {
    let mut scene = build(index, part_id, None, max_blocks);
    if part_id.is_none() {
        scene.left_out = index
            .parts()
            .iter()
            .filter(|part| part.kind >= PartKind::Tests)
            .map(|part| index.files_in_layer(part).len())
            .sum();
    }
    scene
}

/// The building of one folder block of a bigger building: the files that
/// block stands for. `folder` is the block's id and `levels` the
/// `folder_levels` of the scene the block is in.
pub fn build_stack_folder(
    index: &GraphIndex,
    folder: &str,
    levels: usize,
    max_blocks: usize,
) -> StackScene {
    build(index, None, Some((folder, levels)), max_blocks)
}

/// A short name for each folder id: its last folder name, with as many
/// names before it as it takes to tell it from the other folders.
/// `crates/app/src/` and `crates/core/src/` become `app/src` and `core/src`.
fn short_folder_names<'a>(ids: impl Iterator<Item = &'a String>) -> BTreeMap<String, String> {
    let ids: Vec<&String> = ids.collect();
    let tail = |id: &str, names: usize| -> String {
        let parts: Vec<&str> = id.trim_end_matches('/').split('/').collect();
        parts[parts.len().saturating_sub(names)..].join("/")
    };
    ids.iter()
        .map(|id| {
            let depth = id.trim_end_matches('/').split('/').count();
            let names = (1..=depth)
                .find(|&names| {
                    let short = tail(id, names);
                    !ids.iter()
                        .any(|other| other != id && tail(other, names) == short)
                })
                .unwrap_or(depth);
            ((*id).clone(), tail(id, names))
        })
        .collect()
}

/// The folder block a file is in, when a path keeps `levels` folder names.
fn folder_id(path: &str, levels: usize) -> String {
    let folders: Vec<&str> = path.split('/').collect();
    let keep = folders.len().saturating_sub(1).min(levels);
    format!("{}/", folders[..keep].join("/"))
}

fn build(
    index: &GraphIndex,
    part_id: Option<&str>,
    folder: Option<(&str, usize)>,
    max_blocks: usize,
) -> StackScene {
    let reach = index.reach();
    let reach_of = |file: usize| reach.get(&file).copied().unwrap_or(Reach::NoLinks);
    let starts: BTreeSet<usize> = index.program_entry_files().into_iter().collect();
    let (used_by, uses) = index.file_links();
    let (in_renders, out_renders) = render_degrees(index);

    let mut files: Vec<usize> = Vec::new();
    for part in index.parts() {
        let wanted = match part_id {
            Some(id) => part.id == id,
            None => part.kind < PartKind::Tests,
        };
        if wanted {
            files.extend_from_slice(index.files_in_layer(part));
        }
    }
    files.sort_unstable();
    files.dedup();
    let path_of = |file: usize| index.nodes()[file].path.as_deref().unwrap_or("");
    if let Some((folder, levels)) = folder {
        files.retain(|&file| folder_id(path_of(file), levels) == folder);
    }

    let users_of = |file: usize| -> BTreeSet<usize> {
        used_by
            .get(&file)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&user| !index.is_test(user))
            .collect()
    };
    let floor_of = |file: usize| -> usize {
        let shelf = shelf_of_file(
            index,
            file,
            starts.contains(&file),
            &in_renders,
            &out_renders,
            users_of(file).len(),
            uses.get(&file).map_or(0, |all| {
                all.iter().filter(|&&used| !index.is_test(used)).count()
            }),
        );
        FLOORS.iter().position(|&kind| kind == shelf).unwrap_or(0)
    };
    let file_rows = |files: &[usize]| -> Vec<Row> {
        files
            .iter()
            .map(|&file| {
                let node = &index.nodes()[file];
                Row {
                    id: node.id.clone(),
                    plain_label: plain_role_for_file(node),
                    file_label: node.name.clone(),
                    floor: floor_of(file),
                    reach: reach_of(file),
                    loc: node.loc.unwrap_or(0),
                    users: users_of(file).len(),
                    files: 1,
                    no_start: usize::from(!reach_of(file).from_start()),
                }
            })
            .collect()
    };
    if files.len() <= max_blocks {
        return layout(file_rows(&files), None);
    }

    // Too many files: one block per folder. Take the deepest folders that
    // still give few enough blocks.
    let deepest = files
        .iter()
        .map(|&file| path_of(file).split('/').count())
        .max()
        .unwrap_or(1);
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut levels = deepest;
    loop {
        groups.clear();
        for &file in &files {
            groups
                .entry(folder_id(path_of(file), levels))
                .or_default()
                .push(file);
        }
        if groups.len() <= max_blocks || levels == 0 {
            break;
        }
        levels -= 1;
    }
    // All files are in one folder: a single block would open onto itself.
    if groups.len() == 1 {
        return layout(file_rows(&files), None);
    }
    let short_names = short_folder_names(groups.keys());
    let rows = groups
        .into_iter()
        .map(|(folder, members)| {
            let inside: BTreeSet<usize> = members.iter().copied().collect();
            let mut floors = [0usize; 4];
            let mut users: BTreeSet<usize> = BTreeSet::new();
            for &file in &members {
                floors[floor_of(file)] += 1;
                users.extend(users_of(file).difference(&inside));
            }
            // The job most of its files have. Of two equal ones, the upper floor.
            let floor = (0..4).rev().max_by_key(|&f| floors[f]).unwrap_or(0);
            let name = short_names.get(&folder).cloned().unwrap_or_default();
            Row {
                id: folder,
                plain_label: if name.is_empty() {
                    "top folder".to_string()
                } else {
                    name
                },
                file_label: format!("{} files", members.len()),
                floor,
                reach: members
                    .iter()
                    .map(|&file| reach_of(file))
                    .min()
                    .unwrap_or(Reach::NoLinks),
                loc: members
                    .iter()
                    .map(|&file| index.nodes()[file].loc.unwrap_or(0))
                    .sum(),
                users: users.len(),
                files: members.len(),
                no_start: members
                    .iter()
                    .filter(|&&file| !reach_of(file).from_start())
                    .count(),
            }
        })
        .collect();
    layout(rows, Some(levels))
}

/// A made-up building with about `faces` faces to draw, for measuring how
/// fast the app draws. It is the same every time.
pub fn stress_scene(faces: usize) -> StackScene {
    let mut seed: u32 = 0x2545_F491;
    let mut next = |below: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % below
    };
    let rows = (0..faces.div_ceil(3))
        .map(|number| Row {
            id: format!("stress/{number}"),
            plain_label: format!("File {number}"),
            file_label: format!("file{number}.rs"),
            floor: number % 4,
            reach: Reach::Steps((number / 4) % 6),
            loc: 20 + next(900),
            users: next(24) as usize,
            files: 1,
            no_start: 0,
        })
        .collect();
    layout(rows, None)
}

/// The size of a block: wider with more lines, taller with more users.
/// The height stays below `FLOOR_GAP`, so a block never reaches the floor
/// above, and it still grows with every user more.
fn block_size(loc: u32, users: usize) -> (f32, f32, f32) {
    let width = (26.0 + (loc as f32).sqrt() * 3.6).clamp(44.0, 170.0);
    let users = users as f32;
    let height = if users <= 9.0 {
        14.0 + users * 8.0
    } else {
        86.0 + 54.0 * (users - 9.0) / (users - 9.0 + 14.0)
    };
    (width, width * 0.72, height)
}

fn layout(rows: Vec<Row>, folder_levels: Option<usize>) -> StackScene {
    let files = rows.iter().map(|row| row.files).sum();
    let no_start = rows.iter().map(|row| row.no_start).sum();
    // The bands, in order of steps. Files no start leads to come last,
    // in the order of `Reach`.
    let step_values: Vec<Reach> = rows
        .iter()
        .map(|row| row.reach)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let band_of = |reach: Reach| step_values.iter().position(|&s| s == reach).unwrap_or(0);

    let mut cells: Vec<Vec<Vec<StackBlock>>> = vec![vec![Vec::new(); step_values.len()]; 4];
    for row in rows {
        let band = band_of(row.reach);
        let (width, depth, height) = block_size(row.loc, row.users);
        cells[row.floor][band].push(StackBlock {
            id: row.id,
            plain_label: row.plain_label,
            file_label: row.file_label,
            band,
            loc: row.loc,
            users: row.users,
            files: row.files,
            x: 0.0,
            z: 0.0,
            width,
            depth,
            height,
        });
    }
    for cell in cells.iter_mut().flatten() {
        cell.sort_by(|a, b| b.loc.cmp(&a.loc).then_with(|| a.id.cmp(&b.id)));
    }

    // Blocks stand in columns inside their band. A deeper building has
    // longer columns, so it is tried deeper until it is not too wide.
    let mut depth = MIN_DEPTH;
    let (columns, band_widths) = loop {
        let (columns, band_widths) = columns_for(&cells, depth);
        let width: f32 = band_widths.iter().map(|w| w + 2.0 * LANE_PAD).sum();
        if width <= depth * WIDEST || depth > 20_000.0 {
            break (columns, band_widths);
        }
        depth *= 1.25;
    };

    let mut bands = Vec::with_capacity(step_values.len());
    let mut x = 0.0;
    for (number, &reach) in step_values.iter().enumerate() {
        let x1 = x + band_widths[number] + 2.0 * LANE_PAD;
        bands.push(StackBand {
            steps: match reach {
                Reach::Steps(count) => Some(count),
                _ => None,
            },
            reach,
            label: reach.label(),
            x0: x,
            x1,
        });
        x = x1;
    }
    let width = x;

    let mut floors = Vec::with_capacity(4);
    for (floor, floor_columns) in columns.into_iter().enumerate() {
        let mut blocks: Vec<StackBlock> = Vec::new();
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut used: Vec<usize> = Vec::new();
        for (band, band_columns) in floor_columns.into_iter().enumerate() {
            if band_columns.is_empty() {
                continue;
            }
            used.push(band);
            let widths: Vec<f32> = band_columns
                .iter()
                .map(|column| column.iter().map(|b| b.width).fold(0.0, f32::max))
                .collect();
            let total: f32 = widths.iter().sum::<f32>() + (widths.len() - 1) as f32 * COL_GAP;
            let mut column_x = (bands[band].x0 + bands[band].x1) / 2.0 - total / 2.0;
            for (mut column, column_width) in band_columns.into_iter().zip(widths) {
                // Short blocks in front, so that tall ones hide less.
                column.sort_by(|a, b| {
                    a.height
                        .total_cmp(&b.height)
                        .then_with(|| b.loc.cmp(&a.loc))
                        .then_with(|| a.id.cmp(&b.id))
                });
                let filled: f32 = column.iter().map(|b| b.depth).sum::<f32>()
                    + (column.len() - 1) as f32 * ROW_GAP;
                let mut z = (depth - filled) / 2.0;
                let first = blocks.len();
                for mut block in column {
                    block.x = column_x + (column_width - block.width) / 2.0;
                    block.z = z;
                    z += block.depth + ROW_GAP;
                    blocks.push(block);
                }
                ranges.push((first, blocks.len()));
                column_x += column_width + COL_GAP;
            }
        }
        let (x0, x1) = match (used.first(), used.last()) {
            (Some(&first), Some(&last)) => (bands[first].x0, bands[last].x1),
            _ => (0.0, 0.0),
        };
        floors.push(StackFloor {
            kind: FLOORS[floor],
            title: FLOORS[floor].title(),
            means: FLOORS[floor].means(),
            base_y: (FLOORS.len() - 1 - floor) as f32 * FLOOR_GAP,
            x0,
            x1,
            blocks,
            columns: ranges,
        });
    }

    let total_blocks: usize = floors.iter().map(|floor| floor.blocks.len()).sum();
    let mut block_index = HashMap::with_capacity(total_blocks);
    for (floor_idx, floor) in floors.iter().enumerate() {
        for (block_idx, block) in floor.blocks.iter().enumerate() {
            block_index.insert(block.id.clone(), (floor_idx, block_idx));
        }
    }

    StackScene {
        width,
        depth,
        bands,
        floors,
        grouped: folder_levels.is_some(),
        folder_levels: folder_levels.unwrap_or(0),
        files,
        no_start,
        left_out: 0,
        block_index,
    }
}

/// Cuts every cell (one floor, one band) into columns that fit `depth`,
/// and says how wide each band must be for its widest floor.
#[allow(clippy::type_complexity)]
fn columns_for(
    cells: &[Vec<Vec<StackBlock>>],
    depth: f32,
) -> (Vec<Vec<Vec<Vec<StackBlock>>>>, Vec<f32>) {
    let bands = cells.first().map_or(0, Vec::len);
    let mut band_widths = vec![0.0f32; bands];
    let mut all = Vec::with_capacity(cells.len());
    for floor in cells {
        let mut floor_columns = Vec::with_capacity(bands);
        for (band, cell) in floor.iter().enumerate() {
            let mut columns: Vec<Vec<StackBlock>> = Vec::new();
            let mut filled = 0.0;
            for block in cell {
                if columns.is_empty() || filled + ROW_GAP + block.depth > depth - 2.0 * EDGE {
                    columns.push(Vec::new());
                    filled = block.depth;
                } else {
                    filled += ROW_GAP + block.depth;
                }
                if let Some(column) = columns.last_mut() {
                    column.push(block.clone());
                }
            }
            let width: f32 = columns
                .iter()
                .map(|column| column.iter().map(|b| b.width).fold(0.0, f32::max))
                .sum::<f32>()
                + columns.len().saturating_sub(1) as f32 * COL_GAP;
            band_widths[band] = band_widths[band].max(width);
            floor_columns.push(columns);
        }
        all.push(floor_columns);
    }
    (all, band_widths)
}

/// Where the building is seen from. It turns a place in the building into
/// a place on a flat picture, with no perspective: lines that are parallel
/// in the building stay parallel in the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackProjection {
    sin_turn: f32,
    cos_turn: f32,
    sin_tilt: f32,
    cos_tilt: f32,
}

impl StackProjection {
    /// `turn_degrees`: how far the building is turned around its upright
    /// axis. `tilt_degrees`: how far the viewer looks down, 0 = from the
    /// side, 90 = from straight above.
    pub fn new(turn_degrees: f32, tilt_degrees: f32) -> Self {
        let (sin_turn, cos_turn) = turn_degrees.to_radians().sin_cos();
        let (sin_tilt, cos_tilt) = tilt_degrees.to_radians().sin_cos();
        Self {
            sin_turn,
            cos_turn,
            sin_tilt,
            cos_tilt,
        }
    }

    /// The place in the picture of a place in the building. `x` and `z`
    /// lie on a floor, `y` is the height. In the picture, `y` grows downward.
    pub fn project(&self, x: f32, y: f32, z: f32) -> (f32, f32) {
        (
            x * self.cos_turn - z * self.sin_turn,
            -(x * self.sin_turn + z * self.cos_turn) * self.sin_tilt - y * self.cos_tilt,
        )
    }

    /// How far away a place on a floor is. Larger is farther.
    pub fn distance(&self, x: f32, z: f32) -> f32 {
        x * self.sin_turn + z * self.cos_turn
    }

    /// `true` when the side of a block at its smaller `x` faces the viewer.
    pub fn sees_low_x(&self) -> bool {
        self.sin_turn > 0.0
    }

    /// `true` when the side of a block at its smaller `z` faces the viewer.
    pub fn sees_low_z(&self) -> bool {
        self.cos_turn > 0.0
    }

    /// The scale and the offset that fit `scene` into a picture of
    /// `width` by `height`, turned around its middle. The scale does not
    /// change while the building turns, so it does not grow and shrink.
    /// A place `(x, y, z)` of the building lands at
    /// `offset + scale * project(x - scene.width / 2, y, z - scene.depth / 2)`.
    pub fn fit(&self, scene: &StackScene, width: f32, height: f32) -> (f32, (f32, f32)) {
        let reach = (scene.width.powi(2) + scene.depth.powi(2)).sqrt();
        let tall = scene.height() + SLAB;
        let needs_height = reach * self.sin_tilt + tall * self.cos_tilt;
        let scale = (width / reach.max(1.0)).min(height / needs_height.max(1.0));
        // Half of the height is below the middle of the ground floor, half above.
        let middle = (scene.height() - SLAB) / 2.0 * self.cos_tilt;
        (scale, (width / 2.0, height / 2.0 + middle * scale))
    }
}

/// One step of the keyboard through the building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackStep {
    /// To the block before this one on the same floor.
    Before,
    /// To the block after this one on the same floor.
    After,
    /// To the floor above.
    Up,
    /// To the floor below.
    Down,
}

impl StackScene {
    /// Every block with the number of its floor, in the order of the
    /// outline list: the floors from the top, and the blocks of a floor
    /// along the bands from the start.
    pub fn outline(&self) -> impl Iterator<Item = (usize, &StackBlock)> {
        self.floors
            .iter()
            .enumerate()
            .flat_map(|(number, floor)| floor.blocks.iter().map(move |block| (number, block)))
    }

    /// The block the keyboard goes to from the block `from`.
    ///
    /// `Before` and `After` stay on the floor and follow the order of its
    /// blocks. `Up` and `Down` go to the next floor that has blocks, to
    /// the block that stands nearest above or below. At an end the
    /// answer is `from` itself. Without `from`, or when it is not in the
    /// building, the answer is the first block of the building.
    pub fn step_from(&self, from: Option<&str>, step: StackStep) -> Option<String> {
        let Some((floor, block)) = from.and_then(|id| self.find(id)) else {
            return self.outline().next().map(|(_, block)| block.id.clone());
        };
        let blocks = &self.floors[floor].blocks;
        let here = &blocks[block];
        let to = match step {
            StackStep::Before => &blocks[block.saturating_sub(1)],
            StackStep::After => &blocks[(block + 1).min(blocks.len() - 1)],
            StackStep::Up | StackStep::Down => {
                let other = if step == StackStep::Up {
                    self.floors[..floor]
                        .iter()
                        .rev()
                        .find(|floor| !floor.blocks.is_empty())
                } else {
                    self.floors[floor + 1..]
                        .iter()
                        .find(|floor| !floor.blocks.is_empty())
                };
                let middle =
                    |block: &StackBlock| (block.x + block.width / 2.0, block.z + block.depth / 2.0);
                let (x, z) = middle(here);
                let far = |block: &StackBlock| {
                    let (other_x, other_z) = middle(block);
                    (other_x - x).powi(2) + (other_z - z).powi(2)
                };
                other
                    .and_then(|floor| floor.blocks.iter().min_by(|a, b| far(a).total_cmp(&far(b))))
                    .unwrap_or(here)
            }
        };
        Some(to.id.clone())
    }

    /// The floor number and the block number of the block with this id.
    pub fn find(&self, id: &str) -> Option<(usize, usize)> {
        self.block_index.get(id).copied()
    }

    /// The id of the block that shows this file: the file's own block, or
    /// the folder block it is in.
    pub fn block_id_of(&self, file_path: &str) -> Option<String> {
        if self.grouped {
            let id = folder_id(file_path, self.folder_levels);
            self.find(&id).map(|_| id)
        } else {
            self.find(file_path).map(|_| file_path.to_string())
        }
    }

    /// The block seen at a place of the picture: its floor number and its
    /// block number. Of two blocks at the same place, the one in front.
    /// `x` and `y` are in the units of `StackProjection::project`, for a
    /// building turned around its middle (see `StackProjection::fit`).
    pub fn block_at(&self, projection: &StackProjection, x: f32, y: f32) -> Option<(usize, usize)> {
        let (middle_x, middle_z) = (self.width / 2.0, self.depth / 2.0);
        let at = |bx: f32, by: f32, bz: f32| projection.project(bx - middle_x, by, bz - middle_z);
        // An upper floor is drawn over a lower one, so it is asked first.
        for (number, floor) in self.floors.iter().enumerate() {
            for block_number in floor.paint_order(projection).into_iter().rev() {
                let block = &floor.blocks[block_number];
                let (x0, x1) = (block.x, block.x + block.width);
                let (z0, z1) = (block.z, block.z + block.depth);
                let (y0, y1) = (floor.base_y, floor.base_y + block.height);
                let side_x = if projection.sees_low_x() { x0 } else { x1 };
                let side_z = if projection.sees_low_z() { z0 } else { z1 };
                let faces = [
                    [
                        at(x0, y1, z0),
                        at(x1, y1, z0),
                        at(x1, y1, z1),
                        at(x0, y1, z1),
                    ],
                    [
                        at(side_x, y0, z0),
                        at(side_x, y0, z1),
                        at(side_x, y1, z1),
                        at(side_x, y1, z0),
                    ],
                    [
                        at(x0, y0, side_z),
                        at(x1, y0, side_z),
                        at(x1, y1, side_z),
                        at(x0, y1, side_z),
                    ],
                ];
                if faces.iter().any(|face| inside(face, x, y)) {
                    return Some((number, block_number));
                }
            }
        }
        None
    }
}

/// `true` when the place is inside a shape with four corners and no dents.
fn inside(corners: &[(f32, f32); 4], x: f32, y: f32) -> bool {
    let mut left = false;
    let mut right = false;
    for (number, &(ax, ay)) in corners.iter().enumerate() {
        let (bx, by) = corners[(number + 1) % 4];
        let turn = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
        left |= turn > 0.0;
        right |= turn < 0.0;
    }
    !(left && right)
}

impl StackFloor {
    /// The numbers of the blocks in the order to draw them: the farthest
    /// first, so that a nearer block is drawn over the ones behind it.
    ///
    /// Columns never share an `x` and the blocks of a column never share
    /// a `z`, so going through the columns from the far side, and through
    /// each column from its far end, is always right. Nothing is sorted.
    pub fn paint_order(&self, projection: &StackProjection) -> Vec<usize> {
        let mut order = Vec::with_capacity(self.blocks.len());
        let mut push_column = |&(first, last): &(usize, usize)| {
            if projection.sees_low_z() {
                order.extend((first..last).rev());
            } else {
                order.extend(first..last);
            }
        };
        if projection.sees_low_x() {
            self.columns.iter().rev().for_each(&mut push_column);
        } else {
            self.columns.iter().for_each(&mut push_column);
        }
        order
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

    fn make_index(sources: &[(&str, &str)]) -> GraphIndex {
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
            deps: vec!["react".to_string()],
            program: false,
        }];
        GraphIndex::new(graph)
    }

    /// main -> App -> MapView -> api, App -> RehearsePanel -> Dock -> api.
    /// `Orphan` is used by nothing.
    fn web_app() -> GraphIndex {
        make_index(&[
            (
                "src/main.tsx",
                "import { App } from './App';\nexport function start() { return <App />; }\n",
            ),
            (
                "src/App.tsx",
                "import { MapView } from './MapView';\nimport { RehearsePanel } from './RehearsePanel';\nexport function App() { return <div><MapView /><RehearsePanel /></div>; }\n",
            ),
            (
                "src/MapView.tsx",
                "import { fetchData } from './api';\nexport function MapView() { fetchData(); return <div />; }\n",
            ),
            (
                "src/RehearsePanel.tsx",
                "import { Dock } from './Dock';\nexport function RehearsePanel() { return <Dock />; }\n",
            ),
            (
                "src/Dock.tsx",
                "import { fetchData } from './api';\nexport function Dock() { fetchData(); return <div />; }\n",
            ),
            (
                "src/api.ts",
                "export function fetchData() { return 1; }\n",
            ),
            (
                "src/Orphan.ts",
                "export function unused() { return 2; }\n",
            ),
            // Run by hand: no start leads to it, and it uses a file that
            // no start leads to either.
            (
                "src/seed.ts",
                "import { rows } from './seedRows';\nexport function seed() { return rows(); }\n",
            ),
            (
                "src/seedRows.ts",
                "export function rows() { return [1, 2]; }\n",
            ),
            (
                "src/App.test.tsx",
                "import { App } from './App';\ntest('app', () => { App(); });\n",
            ),
        ])
    }

    fn steps_by_path(index: &GraphIndex) -> BTreeMap<String, usize> {
        index
            .steps_from_start()
            .into_iter()
            .map(|(file, steps)| (index.nodes()[file].id.clone(), steps))
            .collect()
    }

    fn find<'a>(scene: &'a StackScene, id: &str) -> (&'a StackFloor, &'a StackBlock) {
        scene
            .floors
            .iter()
            .find_map(|floor| {
                floor
                    .blocks
                    .iter()
                    .find(|block| block.id == id)
                    .map(|block| (floor, block))
            })
            .unwrap_or_else(|| panic!("no block {id}"))
    }

    #[test]
    fn steps_count_the_fewest_links_from_the_start() {
        let steps = steps_by_path(&web_app());
        assert_eq!(steps.get("src/main.tsx"), Some(&0));
        assert_eq!(steps.get("src/App.tsx"), Some(&1));
        assert_eq!(steps.get("src/MapView.tsx"), Some(&2));
        assert_eq!(steps.get("src/RehearsePanel.tsx"), Some(&2));
        assert_eq!(steps.get("src/Dock.tsx"), Some(&3));
        // Through MapView, not through the longer way over Dock.
        assert_eq!(steps.get("src/api.ts"), Some(&3));
        assert_eq!(steps.get("src/Orphan.ts"), None);
        assert_eq!(steps.get("src/App.test.tsx"), None);
    }

    #[test]
    fn a_file_no_start_leads_to_is_sorted_by_what_the_code_says() {
        // A library with examples, like many open projects: it has one
        // start by name, and most files hang on other ways in.
        let index = make_index(&[
            (
                "src/index.ts",
                "import { core } from './core';\nexport function lib() { return core(); }\n",
            ),
            ("src/core.ts", "export function core() { return 1; }\n"),
            (
                "examples/one.ts",
                "import { helper } from './helper';\nexport function one() { return helper(); }\n",
            ),
            (
                "examples/two.ts",
                "import { helper } from './helper';\nexport function two() { return helper(); }\n",
            ),
            (
                "examples/helper.ts",
                "export function helper() { return 2; }\n",
            ),
            ("src/formats/de.ts", "export const DATE = 'd.m.Y';\n"),
            ("src/formats/fr.ts", "export const DATE = 'd/m/Y';\n"),
            // Only a test uses it: the test is its way in.
            ("src/fake.ts", "export function fake() { return 0; }\n"),
            (
                "src/fake.test.ts",
                "import { fake } from './fake';\ntest('fake', () => { fake(); });\n",
            ),
        ]);
        let reach: BTreeMap<String, Reach> = index
            .reach()
            .into_iter()
            .map(|(file, reach)| (index.nodes()[file].id.clone(), reach))
            .collect();
        let of = |id: &str| reach.get(id).copied();
        assert_eq!(of("src/index.ts"), Some(Reach::Steps(0)));
        assert_eq!(of("src/core.ts"), Some(Reach::Steps(1)));
        assert_eq!(of("examples/helper.ts"), Some(Reach::FurtherIn));
        assert_eq!(of("src/formats/de.ts"), Some(Reach::NoLinks));
        assert_eq!(of("src/fake.ts"), Some(Reach::OtherWayIn));
        assert_eq!(of("src/fake.test.ts"), None, "tests are left out");
        // One of the two examples may be picked as a start of its own.
        // The other one is another way in.
        let examples = [of("examples/one.ts"), of("examples/two.ts")];
        assert!(examples.contains(&Some(Reach::OtherWayIn)), "{examples:?}");

        let scene = build_stack(&index, None, MAX_BLOCKS);
        assert_eq!(scene.files, 8);
        assert_eq!(
            scene.no_start,
            reach.values().filter(|reach| !reach.from_start()).count()
        );
        // With folders as blocks, the number counts files, not blocks.
        let folders = build_stack(&index, None, 3);
        assert!(folders.grouped);
        assert_eq!(folders.no_start, scene.no_start);
    }

    #[test]
    fn the_panel_title_says_how_many_files_and_how_many_are_left_out() {
        let mut scene = stress_scene(30);
        assert_eq!(scene.files_title(), "10 files");
        assert_eq!(scene.left_out_note(), None);
        // The building of the whole project: every file that was read is
        // named, and what the others are.
        (scene.files, scene.left_out) = (99, 78);
        assert_eq!(scene.files_title(), "99 files");
        assert_eq!(
            scene.left_out_note().as_deref(),
            Some("the other 78 of the 177 files are tests, documents and settings")
        );
        (scene.files, scene.left_out) = (1_122, 1);
        assert_eq!(
            scene.left_out_note().as_deref(),
            Some("the other one of the 1,123 files is a test, a document or a settings file")
        );
        scene.grouped = true;
        assert_eq!(scene.files_title(), "1,122 files in 10 folders");
        (scene.files, scene.grouped) = (1, false);
        assert_eq!(scene.files_title(), "1 file");
    }

    #[test]
    fn the_person_is_told_when_no_start_leads_to_half_of_the_files() {
        let mut scene = stress_scene(30);
        assert_eq!((scene.files, scene.no_start), (10, 0));
        assert_eq!(scene.no_start_note(), None);
        scene.no_start = 4;
        assert_eq!(scene.no_start_note(), None);
        scene.no_start = 5;
        assert_eq!(
            scene.no_start_note().as_deref(),
            Some("no start leads to 5 of the 10 files")
        );
        (scene.files, scene.no_start) = (1_122, 847);
        assert_eq!(
            scene.no_start_note().as_deref(),
            Some("no start leads to 847 of the 1,122 files")
        );
        // Beside the count of files, the count is not said twice.
        assert_eq!(
            scene.no_start_of_these_note().as_deref(),
            Some("no start leads to 847 of these files")
        );
        scene.no_start = 3;
        assert_eq!(scene.no_start_of_these_note(), None);
        assert_eq!(with_commas(1_234_567), "1,234,567");
        assert_eq!(with_commas(999), "999");
    }

    #[test]
    fn steps_are_as_long_as_the_way_the_panel_shows() {
        let index = web_app();
        let steps = steps_by_path(&index);
        let mut compared = 0;
        for node in index.nodes() {
            if node.kind != crate::model::NodeKind::File {
                continue;
            }
            let route = index.route(&node.id, "").unwrap();
            if route.reason == "ok" {
                assert_eq!(
                    steps.get(&node.id),
                    Some(&(route.steps.len() - 1)),
                    "{}",
                    node.id
                );
                compared += 1;
            } else {
                assert_eq!(steps.get(&node.id), None, "{}", node.id);
            }
        }
        assert_eq!(compared, 6);
    }

    #[test]
    fn every_file_is_one_block_in_the_band_of_its_steps() {
        let index = web_app();
        let scene = build_stack(&index, None, MAX_BLOCKS);
        assert!(!scene.grouped);
        assert_eq!(scene.block_count(), 9, "the test file is left out");
        assert_eq!(scene.files, 9);
        let labels: Vec<&str> = scene.bands.iter().map(|band| band.label.as_str()).collect();
        // After the bands of steps: the files no start leads to, each
        // under what the code says about it. None is called unused.
        assert_eq!(
            labels,
            [
                "start",
                "1 step",
                "2 steps",
                "3 steps",
                "other way in",
                "further in",
                "not linked"
            ]
        );
        assert_eq!(scene.no_start, 3);
        assert_eq!(scene.no_start_note(), None, "3 of 9 is not half");
        for (id, label) in [
            ("src/main.tsx", "start"),
            ("src/App.tsx", "1 step"),
            ("src/RehearsePanel.tsx", "2 steps"),
            ("src/api.ts", "3 steps"),
            ("src/seed.ts", "other way in"),
            ("src/seedRows.ts", "further in"),
            ("src/Orphan.ts", "not linked"),
        ] {
            let (floor, block) = find(&scene, id);
            let band = &scene.bands[block.band];
            assert_eq!(band.label, label, "{id}");
            assert!(
                block.x >= band.x0 && block.x + block.width <= band.x1,
                "{id}"
            );
            assert!(
                block.z >= 0.0 && block.z + block.depth <= scene.depth,
                "{id}"
            );
            assert!(
                floor.x0 <= block.x && block.x + block.width <= floor.x1,
                "{id}"
            );
        }
        assert_eq!(
            find(&scene, "src/main.tsx").0.kind,
            ShelfKind::StartsAndShell
        );
    }

    #[test]
    fn a_file_with_more_users_is_taller() {
        let index = web_app();
        let scene = build_stack(&index, None, MAX_BLOCKS);
        let api = find(&scene, "src/api.ts").1;
        let dock = find(&scene, "src/Dock.tsx").1;
        assert_eq!(api.users, 2);
        assert_eq!(dock.users, 1);
        assert!(api.height > dock.height);
        // Taller with every user more, and never up to the floor above.
        let mut before = 0.0;
        for users in 0..2000 {
            let height = block_size(100, users).2;
            assert!(height > before && height < FLOOR_GAP - SLAB, "{users}");
            before = height;
        }
    }

    #[test]
    fn too_many_files_become_one_block_per_folder() {
        let index = make_index(&[
            ("src/main.ts", "import { a } from './ui/a';\nimport { c } from './data/c';\nexport function start() { a(); c(); }\n"),
            ("src/ui/a.ts", "import { b } from './b';\nexport function a() { b(); }\n"),
            ("src/ui/b.ts", "export function b() { return 1; }\n"),
            ("src/data/c.ts", "import { d } from './d';\nexport function c() { d(); }\n"),
            ("src/data/d.ts", "export function d() { return 1; }\n"),
        ]);
        let scene = build_stack(&index, None, 3);
        assert!(scene.grouped);
        assert_eq!(scene.block_count(), 3);
        assert_eq!(scene.files, 5);
        let ui = find(&scene, "src/ui/").1;
        assert_eq!(ui.files, 2);
        assert_eq!(ui.plain_label, "ui");
        assert_eq!(ui.users, 1, "only main.ts is outside the folder");
        assert_eq!(scene.bands[ui.band].label, "1 step", "its nearest file");
    }

    #[test]
    fn a_folder_block_opens_onto_its_own_files() {
        let index = make_index(&[
            ("src/main.ts", "import { a } from './ui/a';\nimport { c } from './data/c';\nexport function start() { a(); c(); }\n"),
            ("src/ui/a.ts", "import { b } from './b';\nexport function a() { b(); }\n"),
            ("src/ui/b.ts", "export function b() { return 1; }\n"),
            ("src/data/c.ts", "import { d } from './d';\nexport function c() { d(); }\n"),
            ("src/data/d.ts", "export function d() { return 1; }\n"),
        ]);
        let all = build_stack(&index, None, 3);
        let ids = ["crates/app/src/", "crates/core/src/", "docs/"].map(String::from);
        let names = short_folder_names(ids.iter());
        assert_eq!(names["crates/app/src/"], "app/src");
        assert_eq!(names["crates/core/src/"], "core/src");
        assert_eq!(names["docs/"], "docs");
        assert_eq!(all.block_id_of("src/ui/b.ts").as_deref(), Some("src/ui/"));
        assert_eq!(all.block_id_of("src/main.ts").as_deref(), Some("src/"));
        assert_eq!(all.block_id_of("lib/none.ts"), None);

        let ui = build_stack_folder(&index, "src/ui/", all.folder_levels, 3);
        assert!(!ui.grouped);
        assert_eq!(ui.files, 2);
        assert_eq!(
            ui.block_id_of("src/ui/b.ts").as_deref(),
            Some("src/ui/b.ts")
        );
        // Steps are still counted from the start of the whole project.
        let b = find(&ui, "src/ui/b.ts").1;
        assert_eq!(ui.bands[b.band].label, "2 steps");

        // The folder `src/` holds only main.ts: the files under `src/ui/`
        // and `src/data/` have blocks of their own.
        let top = build_stack_folder(&index, "src/", all.folder_levels, 3);
        assert_eq!(top.files, 1);
    }

    #[test]
    fn many_files_of_one_folder_stay_files() {
        let index = make_index(&[
            (
                "src/main.ts",
                "import { a } from './a';\nexport function start() { a(); }\n",
            ),
            (
                "src/a.ts",
                "import { b } from './b';\nexport function a() { b(); }\n",
            ),
            ("src/b.ts", "export function b() { return 1; }\n"),
        ]);
        let scene = build_stack(&index, None, 2);
        assert!(!scene.grouped, "one folder block would open onto itself");
        assert_eq!(scene.block_count(), 3);
    }

    #[test]
    fn a_floor_comes_from_links_in_the_code_not_from_the_name_of_a_file() {
        // Every name here says something else than the code does. Words
        // in a path used to pick the floor ("component", "view", "tab",
        // "api", a file named `index`), and half the floors of a web app
        // were wrong.
        let index = make_index(&[
            (
                "src/main.tsx",
                "import { LoginPage } from './components/LoginPage';\nimport { load } from './store/index';\nexport function main() { load(); return <LoginPage />; }\n",
            ),
            // In a folder named `components`, but it is a whole screen.
            (
                "src/components/LoginPage.tsx",
                "import { ErrorList } from './ErrorList';\nimport { check } from '../api/check';\nexport function LoginPage() { check(); return <ErrorList />; }\n",
            ),
            (
                "src/components/ErrorList.tsx",
                "export function ErrorList() { return <ul />; }\n",
            ),
            // "view" is in "preview", "tab" is in "table".
            (
                "src/previewTable.ts",
                "export function rows() { return [1]; }\n",
            ),
            // Named like the start of something, and it is not one.
            (
                "src/store/index.ts",
                "import { rows } from '../previewTable';\nimport { check } from '../api/check';\nexport function load() { check(); return rows(); }\n",
            ),
            // Two files use it and it uses another one.
            (
                "src/api/check.ts",
                "import { rows } from '../previewTable';\nexport function check() { return rows().length; }\n",
            ),
            ("src/theme.css", "body { margin: 0; }\n"),
        ]);
        let scene = build_stack(&index, None, MAX_BLOCKS);
        let floor_of = |id: &str| {
            let (floor, _) = scene
                .find(id)
                .unwrap_or_else(|| panic!("{id} has no block"));
            scene.floors[floor].title
        };
        for (id, floor) in [
            ("src/main.tsx", "starts & shell"),
            ("src/theme.css", "starts & shell"),
            ("src/components/LoginPage.tsx", "screens"),
            ("src/components/ErrorList.tsx", "shared pieces"),
            ("src/api/check.ts", "shared pieces"),
            ("src/previewTable.ts", "data & helpers"),
            ("src/store/index.ts", "data & helpers"),
        ] {
            assert_eq!(floor_of(id), floor, "{id}");
        }
        // The list beside the picture says what puts a file on a floor.
        for floor in &scene.floors {
            assert_eq!(floor.means, floor.kind.means());
            assert!(!floor.means.is_empty());
        }
    }

    #[test]
    fn blocks_of_a_floor_do_not_overlap() {
        let scene = stress_scene(2500);
        assert_eq!(scene.block_count(), 834);
        assert!(scene.width <= scene.depth * WIDEST);
        for floor in &scene.floors {
            assert_eq!(
                floor.columns.iter().map(|&(a, b)| b - a).sum::<usize>(),
                floor.blocks.len()
            );
            for (i, a) in floor.blocks.iter().enumerate() {
                for b in &floor.blocks[i + 1..] {
                    let apart_x = a.x + a.width <= b.x || b.x + b.width <= a.x;
                    let apart_z = a.z + a.depth <= b.z || b.z + b.depth <= a.z;
                    assert!(apart_x || apart_z, "{} and {}", a.id, b.id);
                }
            }
        }
    }

    #[test]
    fn a_nearer_block_is_drawn_after_the_one_behind_it() {
        let scene = stress_scene(600);
        for turn in [-170.0, -95.0, -40.0, 0.0, 32.0, 89.0, 91.0, 140.0, 180.0] {
            let projection = StackProjection::new(turn, 27.0);
            for floor in &scene.floors {
                let order = floor.paint_order(&projection);
                assert_eq!(order.len(), floor.blocks.len());
                for (drawn, &first) in order.iter().enumerate() {
                    let a = &floor.blocks[first];
                    for &later in &order[drawn + 1..] {
                        let b = &floor.blocks[later];
                        // `a` hides `b` only when every corner of `a` is
                        // nearer than every corner of `b` on an axis.
                        let near_x = if projection.sees_low_x() {
                            a.x + a.width <= b.x
                        } else {
                            a.x >= b.x + b.width
                        };
                        let near_z = if projection.sees_low_z() {
                            a.z + a.depth <= b.z
                        } else {
                            a.z >= b.z + b.depth
                        };
                        let far_x = if projection.sees_low_x() {
                            a.x >= b.x + b.width
                        } else {
                            a.x + a.width <= b.x
                        };
                        let far_z = if projection.sees_low_z() {
                            a.z >= b.z + b.depth
                        } else {
                            a.z + a.depth <= b.z
                        };
                        assert!(
                            !((near_x || near_z) && !(far_x || far_z)),
                            "turn {turn}: {} is in front of {} but drawn first",
                            a.id,
                            b.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_block_under_a_place_of_the_picture_is_found() {
        let scene = stress_scene(300);
        let above = StackProjection::new(20.0, 90.0);
        let (middle_x, middle_z) = (scene.width / 2.0, scene.depth / 2.0);
        // From straight above, the middle of a roof of the top floor shows
        // that block and no other.
        for (number, block) in scene.floors[0].blocks.iter().enumerate() {
            let (x, y) = above.project(
                block.x + block.width / 2.0 - middle_x,
                scene.floors[0].base_y + block.height,
                block.z + block.depth / 2.0 - middle_z,
            );
            assert_eq!(
                scene.block_at(&above, x, y),
                Some((0, number)),
                "{}",
                block.id
            );
        }
        assert_eq!(scene.block_at(&above, 1.0e6, 0.0), None);
        let (floor, block) = scene.find("stress/5").unwrap();
        assert_eq!(scene.floors[floor].blocks[block].id, "stress/5");
        assert_eq!(scene.find("nothing"), None);

        // From the side, a place on the side face of a block that nothing
        // stands in front of shows that block.
        let side = StackProjection::new(0.0, 10.0);
        let floor = &scene.floors[3];
        let front = floor
            .paint_order(&side)
            .last()
            .copied()
            .map(|number| (number, &floor.blocks[number]))
            .unwrap();
        let (x, y) = side.project(
            front.1.x + front.1.width / 2.0 - middle_x,
            floor.base_y + front.1.height / 2.0,
            front.1.z - middle_z,
        );
        assert_eq!(scene.block_at(&side, x, y), Some((3, front.0)));
    }

    #[test]
    fn the_picture_is_flat_from_above_and_fits_its_frame() {
        let above = StackProjection::new(0.0, 90.0);
        let (x, y) = above.project(3.0, 50.0, 4.0);
        assert!((x - 3.0).abs() < 1e-4 && (y + 4.0).abs() < 1e-3);

        let scene = stress_scene(300);
        for turn in [0.0, 32.0, 77.0, 200.0] {
            let projection = StackProjection::new(turn, 27.0);
            let (scale, (ox, oy)) = projection.fit(&scene, 900.0, 700.0);
            for floor in &scene.floors {
                for block in &floor.blocks {
                    for (x, z) in [
                        (block.x, block.z),
                        (block.x + block.width, block.z + block.depth),
                    ] {
                        for y in [floor.base_y - SLAB, floor.base_y + block.height] {
                            let (px, py) =
                                projection.project(x - scene.width / 2.0, y, z - scene.depth / 2.0);
                            let (sx, sy) = (ox + px * scale, oy + py * scale);
                            assert!((0.0..=900.0).contains(&sx), "turn {turn}: x {sx}");
                            assert!((0.0..=700.0).contains(&sy), "turn {turn}: y {sy}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_keyboard_steps_from_block_to_block() {
        let scene = stress_scene(240);
        let with_blocks: Vec<usize> = (0..scene.floors.len())
            .filter(|&floor| !scene.floors[floor].blocks.is_empty())
            .collect();
        assert!(with_blocks.len() >= 2, "the test needs two floors");
        let (top, next) = (with_blocks[0], with_blocks[1]);
        let id = |floor: usize, block: usize| scene.floors[floor].blocks[block].id.clone();

        // No block yet: the first block of the building.
        assert_eq!(scene.step_from(None, StackStep::After), Some(id(top, 0)));
        assert_eq!(
            scene.step_from(Some("no such block"), StackStep::Up),
            Some(id(top, 0))
        );

        // Along a floor and back, and no further than its ends.
        assert_eq!(
            scene.step_from(Some(&id(top, 0)), StackStep::After),
            Some(id(top, 1))
        );
        assert_eq!(
            scene.step_from(Some(&id(top, 1)), StackStep::Before),
            Some(id(top, 0))
        );
        assert_eq!(
            scene.step_from(Some(&id(top, 0)), StackStep::Before),
            Some(id(top, 0))
        );
        let last = scene.floors[top].blocks.len() - 1;
        assert_eq!(
            scene.step_from(Some(&id(top, last)), StackStep::After),
            Some(id(top, last))
        );

        // Down goes to the next floor with blocks, up comes back to the
        // first floor. From the top floor, up stays.
        let down = scene.step_from(Some(&id(top, 0)), StackStep::Down).unwrap();
        assert_eq!(scene.find(&down).unwrap().0, next);
        let up = scene.step_from(Some(&down), StackStep::Up).unwrap();
        assert_eq!(scene.find(&up).unwrap().0, top);
        assert_eq!(
            scene.step_from(Some(&id(top, 0)), StackStep::Up),
            Some(id(top, 0))
        );

        // The outline lists every block once, the top floor first.
        assert_eq!(scene.outline().count(), scene.block_count());
        // O(1) block_index matches every floor and block position exactly.
        for (floor_idx, floor) in scene.floors.iter().enumerate() {
            for (block_idx, block) in floor.blocks.iter().enumerate() {
                assert_eq!(scene.find(&block.id), Some((floor_idx, block_idx)));
                assert_eq!(
                    scene.block_id_of(&block.id).as_deref(),
                    Some(block.id.as_str())
                );
            }
        }
        assert_eq!(scene.find("missing/file.rs"), None);
        assert_eq!(scene.block_id_of("missing/file.rs"), None);
        assert_eq!(scene.outline().next().unwrap().1.id, id(top, 0));
    }
}
