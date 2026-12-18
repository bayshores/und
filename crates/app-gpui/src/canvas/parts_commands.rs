//! The picture of a command-line tool (board A3): its words. The tool's
//! ground holds one block per command, each with a white sign that reads
//! the command as typed ("und scan"); the library's ground holds one
//! block per library file; one bridge per command runs to its first
//! library file. Two notes say what und read about all the commands
//! together: the library function most of them reach, and the one
//! command whose code is in a file not named like it.
//!
//! The boxes are laid out by `und_core::layout_commands` and drawn by
//! `parts_frame.rs`, like the web app picture.

use std::collections::HashMap;
use std::path::Path;

use gpui::{point, size, Bounds, FontWeight};
use und_core::commands::Commands;
use und_core::layout_commands::drawn_commands;
use und_core::layout_parts::{BlockRef, GroundSide, PartsScene};
use und_core::model::{CommandHandler, FileFacts};
use und_core::view::GraphIndex;

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    CodeSpot, DrawOp, FrameView, Measure, Names, PartsColors, PartsWords, Piece, Thing,
};

/// The headline after the project's name.
pub const HEADLINE: &str = "is a command-line tool. each sign is a command you can type";
/// The names of the two grounds.
pub const TOOL_NAME: &str = "the tool";
pub const LIBRARY_NAME: &str = "its library";

/// The size of a sign's words, and its height.
pub const SIGN_SIZE: f32 = 13.0;
pub const SIGN_HEIGHT: f32 = 22.0;
/// Smallest height a sign shrinks to on a narrow window before signs lift.
const MIN_SIGN_HEIGHT: f32 = 16.0;
/// Vertical breathing room kept between neighboring signs in a row.
const SIGN_MIN_GAP: f32 = 3.0;
/// How far a sign's post reaches above the tallest command, and its width.
const POST_HEIGHT: f32 = 10.0;
const POST_WIDTH: f32 = 1.5;
/// The roundness of a sign's corners.
const SIGN_RADIUS: f32 = 8.0;
/// The room inside a sign on each side of its words.
const SIGN_PAD: f32 = 9.0;

/// The words of a command-line tool's picture.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandWords {
    /// What a person types to run the tool: `und`.
    pub program: String,
    /// The sign of each command, by slab of the tool's ground: `und scan`.
    pub signs: Vec<String>,
    /// Commands not drawn, because there were too many: those of the
    /// other pages.
    pub left_out: usize,
    /// The page drawn, and how many there are (`layout_commands::pages`).
    pub page: usize,
    pub pages: usize,
    /// How many commands the next page draws.
    pub next_count: usize,
    pub shared: Option<SharedNote>,
    pub odd: Option<OddNote>,
}

/// The library function most commands reach.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedNote {
    /// How many commands reach it.
    pub count: usize,
    /// Its name as the code writes it: `Store.open`.
    pub function: String,
    /// Where it starts; `block` is its file's block.
    pub spot: CodeSpot,
}

/// The one command whose code is in a file not named like it.
#[derive(Clone, Debug, PartialEq)]
pub struct OddNote {
    /// Its sign: `und diff`.
    pub sign: String,
    /// The name of the file it leads to: `impact.rs`.
    pub file: String,
    /// Where its code is in that file; `block` is the file's block.
    pub spot: CodeSpot,
}

/// The file path and line range shown in the code tray when a command block
/// or sign is clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandCodeSpan {
    pub path: String,
    pub start_line: u32,
    pub end_line: Option<u32>,
}

/// The file and line range of each drawn command on `page`, by slab of the
/// tool's ground.
///
/// A command whose handler is written inline inside a shared dispatcher
/// (`match` arm, closure, or top-level registration) resolves to that inline
/// handler's own `first_line..=last_line` instead of the enclosing function
/// or file. A command whose handler points at a specific line inside a
/// larger node starts at `command.handler.line`. A command with its own
/// handler function gets that function's `start_line..=end_line`.
pub fn command_code_spans(
    index: &GraphIndex,
    commands: &Commands,
    facts: &[(String, FileFacts)],
    page: usize,
) -> Vec<Option<CommandCodeSpan>> {
    let nodes = index.nodes();
    let defined = und_core::commands::by_file(facts);
    let mut inline_ends: HashMap<(&str, &str, u32), u32> = HashMap::new();
    for (path, file_cmds) in &defined {
        for cmd in &file_cmds.commands {
            if let CommandHandler::Inline {
                first_line,
                last_line,
                ..
            } = cmd.handler
            {
                inline_ends.insert((path.as_str(), cmd.name.as_str(), first_line), last_line);
            }
        }
    }
    drawn_commands(commands, page)
        .into_iter()
        .map(|number| {
            let command = &commands.commands[number];
            let handler_node = command.handler.function.unwrap_or(command.handler.file);
            let node = nodes.get(handler_node)?;
            let path = nodes
                .get(command.handler.file)
                .map(|file| file.path.clone().unwrap_or_else(|| file.id.clone()))
                .or_else(|| node.path.clone())?;
            if let Some(&end_line) =
                inline_ends.get(&(path.as_str(), command.name.as_str(), command.handler.line))
            {
                let start_line = command.handler.line.max(1);
                return Some(CommandCodeSpan {
                    path,
                    start_line,
                    end_line: Some(end_line.max(start_line)),
                });
            }
            let node_start = node.start_line.unwrap_or(1).max(1);
            let start_line = if command.handler.line > node_start {
                command.handler.line
            } else {
                node_start
            };
            Some(CommandCodeSpan {
                path,
                start_line,
                end_line: node.end_line.map(|end| end.max(start_line)),
            })
        })
        .collect()
}

impl CommandWords {
    /// The words of `scene` (`build_commands_scene` with the same
    /// `index` and `commands`).
    pub fn of(
        index: &GraphIndex,
        scene: &PartsScene,
        commands: &Commands,
        program: &str,
        page: usize,
    ) -> Self {
        let nodes = index.nodes();
        let path_of = |node: usize| {
            let node = &nodes[node];
            node.path.clone().unwrap_or_else(|| node.id.clone())
        };
        let file_name = |file: usize| {
            let path = path_of(file);
            path.rsplit('/').next().unwrap_or(&path).to_string()
        };
        let tool = &scene.grounds[0];
        let library = scene.grounds.get(1);
        debug_assert_eq!(tool.slabs.len(), drawn_commands(commands, page).len());
        let library_block = |file: usize| {
            library?
                .slabs
                .iter()
                .position(|slab| slab.file == file)
                .map(|slab| BlockRef {
                    ground: 1,
                    slab,
                    block: 0,
                })
        };
        // Slab `k` of the tool's ground is the `k`th command drawn.
        let signs = drawn_commands(commands, page)
            .into_iter()
            .map(|number| {
                let command = &commands.commands[number];
                let cmd_program = command.program.as_deref().unwrap_or(program);
                format!("{cmd_program} {}", command.name)
            })
            .collect();
        let shared = commands.shared.as_ref().and_then(|shared| {
            let file = index.file_of(shared.function)?;
            Some(SharedNote {
                count: shared.count,
                function: code_name(index, shared.function),
                spot: CodeSpot {
                    block: library_block(file)?,
                    path: path_of(file),
                    line: shared.line,
                },
            })
        });
        let odd = commands.odd_one.and_then(|number| {
            let command = commands.commands.get(number)?;
            let file = command.first_library_file?;
            let line = command.chain.last().map_or(1, |place| place.line);
            let cmd_program = command.program.as_deref().unwrap_or(program);
            Some(OddNote {
                sign: format!("{cmd_program} {}", command.name),
                file: file_name(file),
                spot: CodeSpot {
                    block: library_block(file)?,
                    path: path_of(file),
                    line,
                },
            })
        });
        Self {
            program: program.to_string(),
            signs,
            left_out: tool.left_out_functions,
            page,
            pages: und_core::layout_commands::pages(commands),
            next_count: drawn_commands(
                commands,
                (page + 1) % und_core::layout_commands::pages(commands),
            )
            .len(),
            shared,
            odd,
        }
    }

    /// The note on the function most commands reach: "13 of the commands
    /// call `Store.open`", and where it is.
    pub fn shared_pieces(&self, colors: &PartsColors, size: f32, place: f32) -> Vec<Piece> {
        let Some(shared) = &self.shared else {
            return Vec::new();
        };
        vec![
            Piece::plain(
                &format!("{} of the commands call", shared.count),
                colors.text,
                size,
            ),
            Piece::plain(&shared.function, colors.warning, size)
                .mono()
                .whole(),
            Piece::plain(&shared.spot.said(), colors.accent, place)
                .mono()
                .whole()
                .on_new_row(),
        ]
    }

    /// The note on the odd command: "`und diff` is the odd one, its code
    /// is in `impact.rs`", and where.
    pub fn odd_pieces(&self, colors: &PartsColors, size: f32, place: f32) -> Vec<Piece> {
        let Some(odd) = &self.odd else {
            return Vec::new();
        };
        vec![
            Piece::plain(&odd.sign, colors.text, size)
                .mono()
                .bold()
                .whole(),
            Piece::plain(
                "works differently from the others. its code is in",
                colors.text,
                size,
            ),
            Piece::plain(&odd.file, colors.warning, size).mono().whole(),
            Piece::plain(&odd.spot.said(), colors.accent, place)
                .mono()
                .whole()
                .on_new_row(),
        ]
    }

    /// Under the headline when commands were left out: "3 more commands
    /// aren't drawn here". The key `→` shows them (`next_words`).
    pub fn left_out_pieces(&self, colors: &PartsColors, size: f32) -> Option<Vec<Piece>> {
        let text = match self.left_out {
            0 => return None,
            1 => "1 more command isn't drawn here".to_string(),
            n => format!("{n} more commands aren't drawn here"),
        };
        Some(vec![Piece::plain(&text, colors.text, size)])
    }

    /// The words of the key `→`: "Next 3 commands", or "First 20 commands"
    /// on the last page.
    pub fn next_words(&self) -> String {
        if self.page + 1 < self.pages {
            format!("Next {} commands", self.next_count)
        } else {
            format!("First {} commands", self.next_count)
        }
    }
}

/// The headline: "und is a command-line tool, each white sign is a
/// command you can type", the project's name in the accent color.
pub fn top_line_pieces(project: &str, colors: &PartsColors, size: f32) -> Vec<Piece> {
    vec![
        Piece::plain(project, colors.accent, size).naming(Names::Project),
        Piece::plain(HEADLINE, colors.text, size),
    ]
}

/// The words of the picture's boxes: the grounds are "the tool" and "its
/// library", the commands' blocks carry no name, the other words are
/// those of any picture of parts.
pub fn parts_words(index: &GraphIndex, scene: &PartsScene, project: &str) -> PartsWords {
    let mut words = PartsWords::of(index, scene, project);
    // The commands' blocks carry no name: the sign names the command, and
    // the handler's name shows when the command is followed.
    for (g, ground) in scene.grounds.iter().enumerate() {
        if ground.side == GroundSide::Sends {
            for names in &mut words.blocks[g] {
                names.iter_mut().for_each(String::clear);
            }
        }
    }
    for (g, ground) in scene.grounds.iter().enumerate() {
        words.grounds[g] = match ground.side {
            GroundSide::Sends => TOOL_NAME,
            GroundSide::Answers => LIBRARY_NAME,
        }
        .to_string();
    }
    words
}

/// The white signs of the commands, each on a post above the far end of
/// its block, at `places` (from `sign_places`). Returns where they stand,
/// for the clicks. `shown` returns `(alpha, rise)` for each slab (both
/// `0..=1`): `alpha` is the opacity (dimmed signs stay low-alpha), and
/// `rise` is how far the sign has come in with its block so dimming a
/// settled sign does not shift it down into a neighbor.
pub fn sign_ops(
    ops: &mut Vec<DrawOp>,
    places: Vec<Option<SignPlace>>,
    words: &CommandWords,
    colors: &PartsColors,
    shown: &dyn Fn(usize) -> (f32, f32),
) -> Vec<Option<SignPlace>> {
    let mut posts = ops.len();
    for (slab, text) in words.signs.iter().enumerate() {
        let (alpha, rise) = shown(slab);
        if alpha <= 0.0 {
            continue;
        }
        let Some(Some(place)) = places.get(slab).copied() else {
            continue;
        };
        let scale = place.bounds.size.height / SIGN_HEIGHT;
        let metrics = SignMetrics {
            height: place.bounds.size.height,
            size: SIGN_SIZE * scale,
            pad: SIGN_PAD * scale,
            radius: SIGN_RADIUS * scale,
        };
        let lift = (1.0 - rise) * 4.0;
        let mut bounds = place.bounds;
        bounds.origin.y += lift;
        // The posts go under every sign, so no post crosses a sign.
        ops.insert(
            posts,
            DrawOp::Line {
                from: place.foot,
                to: point(place.top.x, place.top.y + lift),
                width: POST_WIDTH,
                color: colors.white.opacity(alpha * 0.8),
                what: Thing::Sign(slab),
            },
        );
        posts += 1;
        ops.push(DrawOp::Rect {
            bounds,
            radius: metrics.radius,
            fill: colors.white.opacity(alpha),
            border: Some(colors.canvas.opacity(0.35 * alpha)),
            what: Thing::Sign(slab),
        });
        // Dimmed signs blend toward the dark canvas; switch to soft light ink
        // when the blended pill is dark so the label stays readable.
        let pill_l = colors.canvas.l + (colors.white.l - colors.canvas.l) * alpha;
        let ink = if pill_l < 0.45 {
            colors.white.opacity((alpha * 2.4).min(0.75))
        } else {
            colors.canvas.opacity(alpha.sqrt())
        };
        ops.push(DrawOp::Text {
            text: text.clone(),
            at: point(bounds.origin.x + metrics.pad, bounds.origin.y),
            size: metrics.size,
            line_height: metrics.height,
            color: ink,
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what: Thing::Sign(slab),
        });
    }
    places
}

/// Sign box dimensions scaled to the vertical step between neighboring slabs.
#[derive(Clone, Copy, Debug)]
struct SignMetrics {
    height: f32,
    size: f32,
    pad: f32,
    radius: f32,
}

fn sign_metrics(scene: &PartsScene, view: &FrameView) -> SignMetrics {
    let Some(ground) = scene
        .grounds
        .first()
        .filter(|g| g.side == GroundSide::Sends)
    else {
        return SignMetrics {
            height: SIGN_HEIGHT,
            size: SIGN_SIZE,
            pad: SIGN_PAD,
            radius: SIGN_RADIUS,
        };
    };
    let tallest = ground
        .slabs
        .iter()
        .filter_map(|slab| slab.blocks.first())
        .map(|block| block.area.y + block.area.height)
        .fold(0.0, f32::max);
    let mut min_dy = f32::INFINITY;
    for row in [0usize, 1] {
        let mut ys: Vec<f32> = ground
            .slabs
            .iter()
            .filter(|slab| slab.row == row)
            .filter_map(|slab| slab.blocks.first())
            .map(|block| {
                let a = block.area;
                view.at(a.x + a.width / 2.0, tallest, a.z + a.depth).y
            })
            .collect();
        ys.sort_by(f32::total_cmp);
        for pair in ys.windows(2) {
            let dy = pair[1] - pair[0];
            if dy > 0.5 {
                min_dy = min_dy.min(dy);
            }
        }
    }
    let height = if min_dy.is_finite() {
        (min_dy - SIGN_MIN_GAP).clamp(MIN_SIGN_HEIGHT, SIGN_HEIGHT)
    } else {
        SIGN_HEIGHT
    };
    let scale = height / SIGN_HEIGHT;
    SignMetrics {
        height,
        size: SIGN_SIZE * scale,
        pad: SIGN_PAD * scale,
        radius: SIGN_RADIUS * scale,
    }
}

/// True when two sign boxes come closer than `gap` horizontally and vertically.
fn signs_touch(a: &Bounds<f32>, b: &Bounds<f32>, gap: f32) -> bool {
    a.origin.x < b.origin.x + b.size.width + gap
        && b.origin.x < a.origin.x + a.size.width + gap
        && a.origin.y < b.origin.y + b.size.height + gap
        && b.origin.y < a.origin.y + a.size.height + gap
}

/// A function's name as the code writes it: `Store.open` for a method,
/// `open_map` for a function.
fn code_name(index: &GraphIndex, node: usize) -> String {
    let id = &index.nodes()[node].id;
    id.rsplit_once('#').map_or_else(
        || index.nodes()[node].name.clone(),
        |(_, name)| name.to_string(),
    )
}

/// Where the sign of one command stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignPlace {
    pub bounds: Bounds<f32>,
    /// Where its post stands: the middle of the far edge of its block's
    /// roof.
    pub foot: Pt,
    /// Where the post meets the sign.
    pub top: Pt,
}

impl SignPlace {
    /// The same sign reaching to the other side of its post.
    pub fn mirrored(self) -> SignPlace {
        let mut bounds = self.bounds;
        bounds.origin.x = 2.0 * self.top.x - bounds.origin.x - bounds.size.width;
        SignPlace { bounds, ..self }
    }
}

/// Where the sign of each command stands, by slab of the tool's ground.
/// Each stands on a post from the middle of the far edge of its block's
/// roof, all at the height of the tallest command plus `POST_HEIGHT`, so
/// that the signs of one row stand on one line with equal gaps. A sign of
/// the back row reaches to the left of its post, one of the front row to
/// the right, so the two rows keep apart.
pub fn sign_places(
    scene: &PartsScene,
    view: &FrameView,
    words: &CommandWords,
    measure: &dyn Measure,
) -> Vec<Option<SignPlace>> {
    let Some(ground) = scene
        .grounds
        .first()
        .filter(|g| g.side == GroundSide::Sends)
    else {
        return Vec::new();
    };
    let metrics = sign_metrics(scene, view);
    let tallest = ground
        .slabs
        .iter()
        .filter_map(|slab| slab.blocks.first())
        .map(|block| block.area.y + block.area.height)
        .fold(0.0, f32::max);
    let mut places: Vec<Option<SignPlace>> = (0..words.signs.len())
        .map(|slab| {
            let found = ground.slabs.get(slab)?;
            let a = found.blocks.first()?.area;
            let width = measure.width(&words.signs[slab], metrics.size, FontWeight::NORMAL, true)
                + 2.0 * metrics.pad;
            let foot = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth);
            let hang = view.at(a.x + a.width / 2.0, tallest, a.z + a.depth);
            let top = point(hang.x, hang.y - POST_HEIGHT);
            let x = if found.row == 0 {
                top.x - metrics.pad
            } else {
                top.x - width + metrics.pad
            };
            Some(SignPlace {
                bounds: Bounds {
                    origin: point(x, top.y - metrics.height),
                    size: size(width, metrics.height),
                },
                foot,
                top,
            })
        })
        .collect();
    // Safety net for ultra-narrow views where even `MIN_SIGN_HEIGHT` overlaps:
    // lift any higher sign straight up on its post until it clears lower ones.
    let mut order: Vec<usize> = (0..places.len()).filter(|&i| places[i].is_some()).collect();
    order.sort_by(|&a, &b| {
        places[b]
            .unwrap()
            .bounds
            .origin
            .y
            .total_cmp(&places[a].unwrap().bounds.origin.y)
    });
    let mut placed: Vec<Bounds<f32>> = Vec::with_capacity(order.len());
    for i in order {
        let Some(mut place) = places[i] else {
            continue;
        };
        while let Some(hit) = placed
            .iter()
            .find(|other| signs_touch(&place.bounds, other, 1.0))
        {
            let shift =
                (place.bounds.origin.y + place.bounds.size.height) - (hit.origin.y - SIGN_MIN_GAP);
            if shift <= 0.0 {
                break;
            }
            place.bounds.origin.y -= shift;
            place.top.y -= shift;
        }
        placed.push(place.bounds);
        places[i] = Some(place);
    }
    places
}

/// The program's name as a person types it, from the tool part's
/// manifest: a Rust `[[bin]]`'s name, else the package's; the first of a
/// Python project's `[project.scripts]`, else its name; a `package.json`'s
/// `bin`, else its name. `None` when the manifest says none.
pub fn program_name(root: &Path, manifest: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(manifest)).ok()?;
    let file = manifest.rsplit('/').next().unwrap_or(manifest);
    match file {
        "Cargo.toml" => {
            toml_value(&text, "[[bin]]", "name").or_else(|| toml_value(&text, "[package]", "name"))
        }
        "pyproject.toml" => toml_first_key(&text, "[project.scripts]")
            .or_else(|| toml_value(&text, "[project]", "name")),
        "package.json" => {
            let json: serde_json::Value = serde_json::from_str(&text).ok()?;
            match json.get("bin") {
                Some(serde_json::Value::Object(bins)) => bins.keys().next().cloned(),
                _ => json.get("name")?.as_str().map(|name| {
                    // `@scope/tool` is typed as `tool`.
                    name.rsplit('/').next().unwrap_or(name).to_string()
                }),
            }
        }
        "go.mod" => text
            .lines()
            .map(|line| line.split("//").next().unwrap_or("").trim())
            .find_map(|line| line.strip_prefix("module "))
            .and_then(|module| {
                let mut parts = module.trim().rsplit('/');
                let last = parts.next()?;
                let is_major = last
                    .strip_prefix('v')
                    .is_some_and(|n| n.parse::<u32>().is_ok_and(|v| v >= 2));
                if is_major {
                    parts.next()
                } else {
                    Some(last)
                }
            })
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

/// The lines of the TOML table `header`, up to the next table.
fn toml_table<'a>(text: &'a str, header: &str) -> Option<Vec<&'a str>> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| *line == header)?;
    Some(lines.take_while(|line| !line.starts_with('[')).collect())
}

/// The string value of `key` in the TOML table `header`.
fn toml_value(text: &str, header: &str, key: &str) -> Option<String> {
    toml_table(text, header)?.into_iter().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"').to_string())
    })
}

/// The first key in the TOML table `header`.
fn toml_first_key(text: &str, header: &str) -> Option<String> {
    toml_table(text, header)?.into_iter().find_map(|line| {
        let (name, _) = line.split_once('=')?;
        let name = name.trim().trim_matches('"');
        (!name.is_empty() && !name.starts_with('#')).then(|| name.to_string())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    use und_core::store::Store;
    use und_core::{scan, ScanOptions};

    use super::*;
    use gpui::Hsla;

    use crate::canvas::parts::{PartsPicture, PartsState};
    use crate::canvas::parts_frame::{
        build_frame, ActionKey, Frame, FrameInput, NoteKind, PartsMode, Target, FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
    use crate::theme::ThemeTokens;
    use und_core::layout_parts::BlockRef;

    /// The repo's own folders: `fixtures/<name>`, or `crates` for und.
    pub(crate) fn folder(name: &str) -> PathBuf {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        match name {
            "und" => repo.join("crates"),
            _ => repo.join("fixtures").join(name),
        }
    }

    /// A click tool named `und` with four commands, three of which open
    /// the map and one whose code is in a file not named like it: both
    /// notes hold. Written into `root`.
    pub(crate) fn write_odd_tool(root: &Path) {
        let files = [
            (
                "tool/main.py",
                "import click\nfrom lib import impact, pack, scan, store, tour\n\n\
                 @click.group()\ndef cli():\n    pass\n\n\
                 @cli.command(\"scan\")\ndef run_scan():\n    scan.work()\n    store.open_map()\n\n\
                 @cli.command(\"pack\")\ndef run_pack():\n    pack.work()\n    store.open_map()\n\n\
                 @cli.command(\"tour\")\ndef run_tour():\n    tour.work()\n    store.open_map()\n\n\
                 @cli.command(\"diff\")\ndef run_diff():\n    impact.work()\n    store.open_map()\n",
            ),
            ("lib/__init__.py", ""),
            (
                "pyproject.toml",
                "[project]\nname = \"und\"\n\n[project.scripts]\nund = \"tool.main:cli\"\n",
            ),
            ("lib/store.py", "def open_map():\n    return {}\n"),
            ("lib/scan.py", "def work():\n    return 1\n"),
            ("lib/pack.py", "def work():\n    return 1\n"),
            ("lib/tour.py", "def work():\n    return 1\n"),
            ("lib/impact.py", "def work():\n    return 1\n"),
        ];
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    /// A folder name in the temp folder that no other test of this run
    /// uses.
    fn unique(label: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("und-commands-{label}-{}-{n}", std::process::id()))
    }

    /// The picture of the tool in `root`, scanned, by the app's own way.
    /// Each folder is scanned once per test run: scanning `und` itself
    /// took about 2.5 s, and many tests ask for the same pictures. A
    /// folder made for one test has a name of its own, so it is never
    /// mixed up with another.
    pub(crate) fn picture_of(root: &Path, name: &str) -> PartsPicture {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex, OnceLock};
        type Once = Arc<OnceLock<PartsPicture>>;
        static SCANNED: OnceLock<Mutex<HashMap<(PathBuf, String), Once>>> = OnceLock::new();
        let once: Once = SCANNED
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry((root.to_path_buf(), name.to_string()))
            .or_default()
            .clone();
        // Outside the lock of the list: two different folders are scanned
        // side by side, two asks for one folder wait for one scan.
        once.get_or_init(|| scan_picture(root, name)).clone()
    }

    fn scan_picture(root: &Path, name: &str) -> PartsPicture {
        let db = unique(name).with_extension("db");
        scan(&ScanOptions {
            root: root.to_path_buf(),
            db_path: Some(db.clone()),
            force: true,
        })
        .unwrap();
        let store = Store::open(&db).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture = if name == "und" {
            let requests =
                und_core::requests::requests_in_store(&index, &store).unwrap_or_default();
            PartsPicture::of_commands(&index, &store, &requests, name, root)
        } else {
            PartsPicture::from_store(&index, &store, name, root)
        }
        .unwrap_or_else(|| panic!("{name} has a picture"));
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        picture
    }

    /// The pictures of the stills: und itself, the two samples, and the
    /// tool with both notes.
    pub(crate) fn pictures() -> Vec<(&'static str, PartsPicture)> {
        let odd = unique("odd-tool");
        let _ = std::fs::remove_dir_all(&odd);
        write_odd_tool(&odd);
        let pictures = vec![
            ("und", picture_of(&folder("und"), "und")),
            ("cli-rust", picture_of(&folder("cli-rust"), "cli-rust")),
            (
                "cli-python",
                picture_of(&folder("cli-python"), "cli-python"),
            ),
            ("odd", picture_of(&odd, "und")),
        ];
        let _ = std::fs::remove_dir_all(&odd);
        pictures
    }

    /// The frame of `picture` at rest in a window of `room`.
    pub(crate) fn frame_of(
        picture: &PartsPicture,
        room: (f32, f32),
        t: f32,
        reduce_motion: bool,
        colors: &PartsColors,
        measure: &dyn Measure,
    ) -> crate::canvas::parts_frame::Frame {
        let commands = picture.commands.as_ref().expect("a command-line tool");
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors,
                size: room,
                t,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: picture.first_way().is_some(),
                    commands: Some(&commands.pages[commands.page].said),
                    ..PartsMode::default()
                },
            },
            measure,
        )
    }

    /// Writes the stills of und itself and the two samples into the
    /// folder `UND_COMMANDS_OUT` names, at 1280 by 800 and 1424 by 838.
    #[test]
    #[ignore]
    fn commands_svg_writes_the_stills() {
        let Ok(out) = std::env::var("UND_COMMANDS_OUT") else {
            eprintln!("UND_COMMANDS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        for (name, picture) in pictures() {
            for room in [(1280.0, 800.0), (1424.0, 838.0)] {
                let frame = frame_of(&picture, room, 12.0, true, &colors, &measure);
                let svg = to_svg(&frame.ops, room.0, room.1, colors.canvas, &fonts);
                let file = out.join(format!("{name}-{}.svg", room.0 as u32));
                std::fs::write(&file, svg).unwrap();
            }
        }
    }

    /// Writes the frames of the clip of und itself into the folder
    /// `UND_COMMANDS_CLIP` names: 7 seconds at 30 frames a second, from
    /// the moment the picture appears, at 1424 by 838.
    #[test]
    #[ignore]
    fn commands_svg_writes_the_clip() {
        let Ok(out) = std::env::var("UND_COMMANDS_CLIP") else {
            eprintln!("UND_COMMANDS_CLIP is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let picture = picture_of(&folder("und"), "und");
        let room = (1424.0, 838.0);
        for n in 0..210 {
            let frame = frame_of(&picture, room, n as f32 / 30.0, false, &colors, &measure);
            let svg = to_svg(&frame.ops, room.0, room.1, colors.canvas, &fonts);
            std::fs::write(out.join(format!("f{n:04}.svg")), svg).unwrap();
        }
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> Vec<(String, bool, Hsla)> {
        frame
            .ops
            .iter()
            .filter(|op| what(op.what()))
            .filter_map(|op| match op {
                DrawOp::Text {
                    text, mono, color, ..
                } => Some((text.clone(), *mono, *color)),
                _ => None,
            })
            .collect()
    }

    fn said(frame: &Frame, what: Thing) -> String {
        texts(frame, |thing| thing == what)
            .into_iter()
            .map(|(text, _, _)| text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn text_rects(
        frame: &Frame,
        what: impl Fn(Thing) -> bool,
        measure: &dyn Measure,
    ) -> Vec<(String, Bounds<f32>)> {
        frame
            .ops
            .iter()
            .filter(|op| what(op.what()))
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    at,
                    size: font,
                    line_height,
                    weight,
                    mono,
                    ..
                } => Some((
                    text.clone(),
                    Bounds {
                        origin: *at,
                        size: size(measure.width(text, *font, *weight, *mono), *line_height),
                    },
                )),
                _ => None,
            })
            .collect()
    }

    fn sign_rects(frame: &Frame) -> Vec<Bounds<f32>> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Rect {
                    bounds,
                    what: Thing::Sign(_),
                    ..
                } => Some(*bounds),
                _ => None,
            })
            .collect()
    }

    fn overlap(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
        a.origin.x < b.origin.x + b.size.width
            && b.origin.x < a.origin.x + a.size.width
            && a.origin.y < b.origin.y + b.size.height
            && b.origin.y < a.origin.y + a.size.height
    }

    /// A place said as `path:line`, in the mono face.
    fn is_place(text: &str, mono: bool) -> bool {
        mono && text
            .strip_prefix("line ")
            .and_then(|rest| rest.split_once(" of "))
            .is_some_and(|(line, path)| line.parse::<u32>().is_ok() && path.contains('.'))
    }

    #[test]
    fn every_button_of_the_commands_picture_is_where_it_is_drawn_and_none_overlap() {
        use crate::canvas::parts_buttons::button_faults;
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let mut faults = Vec::new();
        let mut buttons = 0;
        for (name, picture) in pictures() {
            for room in [(1280.0, 800.0), (1424.0, 838.0)] {
                let frame = frame_of(&picture, room, 12.0, false, &colors, &measure);
                buttons += frame
                    .ops
                    .iter()
                    .filter(|op| matches!(op, DrawOp::Button { .. }))
                    .count();
                faults.extend(button_faults(
                    &frame.hits,
                    &frame.ops,
                    room,
                    colors.canvas,
                    &format!("{name} at {room:?}"),
                ));
            }
        }
        assert!(buttons >= 2, "{buttons} buttons were checked");
        assert!(faults.is_empty(), "{faults:#?}");
    }

    #[test]
    fn the_picture_says_what_board_a3_says() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        for (name, picture) in pictures() {
            let commands = picture.commands.as_ref().unwrap();
            let words = &commands.pages[0].said;
            for room in [(1280.0, 800.0), (1424.0, 838.0)] {
                let frame = frame_of(&picture, room, 12.0, false, &colors, &measure);
                // The headline, the project's name in the accent color.
                let line = texts(&frame, |thing| thing == Thing::TopLine);
                assert_eq!(
                    said(&frame, Thing::TopLine),
                    format!("{} {HEADLINE}", picture.words.project),
                    "{name}"
                );
                assert!(line
                    .iter()
                    .any(|(text, _, color)| *text == picture.words.project
                        && *color == colors.accent));
                // One sign per command, in the mono face, none over another
                // and all inside the window.
                let signs = texts(&frame, |thing| matches!(thing, Thing::Sign(_)));
                assert_eq!(signs.len(), picture.scene.grounds[0].slabs.len(), "{name}");
                assert!(signs.iter().all(
                    |(text, mono, _)| *mono && text.starts_with(&format!("{} ", words.program))
                ));
                let rects = sign_rects(&frame);
                for (i, a) in rects.iter().enumerate() {
                    assert!(
                        a.origin.x >= 0.0
                            && a.origin.y >= 0.0
                            && a.origin.x + a.size.width <= room.0
                            && a.origin.y + a.size.height <= room.1,
                        "{name}: a sign off the window"
                    );
                    for b in &rects[i + 1..] {
                        assert!(
                            !overlap(a, b),
                            "{name}: two signs overlap at {room:?}: {a:?} {b:?}"
                        );
                    }
                }
                // Each sign covers no other sign, no library file's name, no
                // bridge's landing place and no ground's name.
                let view = frame.view.as_ref().unwrap();
                let places = sign_places(&picture.scene, view, words, &measure);
                let mut kept: Vec<(String, Bounds<f32>)> = text_rects(
                    &frame,
                    |thing| {
                        matches!(thing, Thing::GroundName(_))
                            || matches!(thing, Thing::BlockName(at) if at.ground == 1)
                    },
                    &measure,
                );
                for bridge in &picture.scene.bridges {
                    let a = bridge.area;
                    let land = view.at(a.x + a.width / 2.0, a.y + a.height, a.z);
                    kept.push((
                        format!("the landing of {}", bridge.path),
                        Bounds {
                            origin: point(land.x - 3.0, land.y - 3.0),
                            size: size(6.0, 6.0),
                        },
                    ));
                }
                for place in places.iter().flatten() {
                    for (what, rect) in &kept {
                        assert!(
                            !overlap(&place.bounds, rect),
                            "{name} at {room:?}: a sign covers {what}"
                        );
                    }
                }
                // The signs of each row stand on one straight line with
                // equal gaps: from one to the next, a whole number of
                // equal steps (a slot stays empty between two files).
                for row in [0, 1] {
                    let tops: Vec<Pt> = places
                        .iter()
                        .enumerate()
                        .filter(|(slab, _)| picture.scene.grounds[0].slabs[*slab].row == row)
                        .filter_map(|(_, place)| place.map(|place| place.top))
                        .collect();
                    let steps: Vec<Pt> = tops
                        .windows(2)
                        .map(|w| point(w[1].x - w[0].x, w[1].y - w[0].y))
                        .collect();
                    let Some(unit) = steps
                        .iter()
                        .copied()
                        .min_by(|a, b| a.x.abs().total_cmp(&b.x.abs()))
                    else {
                        continue;
                    };
                    for step in &steps {
                        let n = (step.x / unit.x).round();
                        assert!(
                            n >= 1.0
                                && (step.x - n * unit.x).abs() < 0.5
                                && (step.y - n * unit.y).abs() < 0.5,
                            "{name}: row {row} is not one line with equal gaps"
                        );
                    }
                }
                // A click on a sign follows its command; on one that leads
                // nowhere it opens its code. The keys are clicked as well.
                for (slab, place) in places.iter().enumerate() {
                    let place = place.unwrap();
                    let middle = point(
                        place.bounds.origin.x + place.bounds.size.width / 2.0,
                        place.bounds.origin.y + place.bounds.size.height / 2.0,
                    );
                    let hit = frame
                        .hits
                        .iter()
                        .rev()
                        .find(|hit| hit.area.contains(&middle))
                        .map(|hit| hit.target);
                    let from = BlockRef {
                        ground: 0,
                        slab,
                        block: 0,
                    };
                    let want = picture
                        .scene
                        .bridges
                        .iter()
                        .position(|bridge| bridge.from_block == Some(from))
                        .map_or(Target::Block(from), Target::Bridge);
                    assert_eq!(hit, Some(want), "{name}: the sign of slab {slab}");
                }
                for key in [ActionKey::FollowCommand, ActionKey::OtherCommands] {
                    let has = frame.hits.iter().any(|hit| hit.target == Target::Key(key));
                    let shown = key == ActionKey::FollowCommand || words.left_out > 0;
                    assert_eq!(has, shown, "{name}: {key:?}");
                }
                // The commands' blocks carry no name; the files do.
                assert!(texts(
                    &frame,
                    |thing| matches!(thing, Thing::BlockName(at) if at.ground == 0)
                )
                .is_empty());
                assert!(!texts(
                    &frame,
                    |thing| matches!(thing, Thing::BlockName(at) if at.ground == 1)
                )
                .is_empty());
                // The grounds' names.
                assert_eq!(said(&frame, Thing::GroundName(0)), TOOL_NAME);
                assert_eq!(said(&frame, Thing::GroundName(1)), LIBRARY_NAME);
                // The main key: Enter, "See what happens".
                let keys: Vec<Thing> = frame
                    .ops
                    .iter()
                    .map(DrawOp::what)
                    .filter(|thing| matches!(thing, Thing::Key(_)))
                    .collect();
                // With commands left out, also `→` for the next page.
                let mut want = vec![Thing::Key(ActionKey::FollowCommand)];
                if words.left_out > 0 {
                    want.push(Thing::Key(ActionKey::OtherCommands));
                }
                want.push(Thing::Key(ActionKey::AddScreen));
                assert_eq!(keys, want, "{name}");
                assert_eq!(
                    said(&frame, Thing::KeyWords(ActionKey::FollowCommand)),
                    "See what happens"
                );
                assert_eq!(ActionKey::FollowCommand.label(), "Enter");
                // The notes, each with its place in the mono face.
                for (kind, there) in [
                    (NoteKind::Shared, words.shared.is_some()),
                    (NoteKind::Odd, words.odd.is_some()),
                ] {
                    let note = texts(&frame, |thing| thing == Thing::Note(kind));
                    assert_eq!(!note.is_empty(), there, "{name}: {kind:?}");
                    if there {
                        assert!(
                            note.iter().any(|(text, mono, _)| is_place(text, *mono)),
                            "{name}: {kind:?} has no place: {note:?}"
                        );
                    }
                }
                // No tag on a bridge; a line under the headline only when
                // commands are left out.
                assert!(texts(&frame, |thing| matches!(thing, Thing::Tag(_))).is_empty());
                assert_eq!(
                    texts(&frame, |thing| thing == Thing::Mark).is_empty(),
                    words.left_out == 0
                );
            }
            match name {
                "und" => {
                    let shared = words.shared.as_ref().unwrap();
                    assert_eq!(shared.function, "Store.open");
                    assert!(shared.count >= und_core::commands::SHARED_AT_LEAST);
                    assert!(shared.spot.path.ends_with("core/src/store.rs"));
                    assert!(words.odd.is_none());
                    assert_eq!(words.signs.len(), 20);
                }
                "cli-rust" => {
                    // By library file, then by name.
                    let mut signs = words.signs.clone();
                    signs.sort();
                    assert_eq!(
                        signs,
                        [
                            "notes add",
                            "notes list",
                            "notes reindex",
                            "notes tag remove"
                        ]
                    );
                }
                "odd" => {
                    let odd = words.odd.as_ref().unwrap();
                    assert_eq!(
                        (odd.sign.as_str(), odd.file.as_str()),
                        ("und diff", "impact.py")
                    );
                }
                _ => {}
            }
        }
    }

    #[test]
    fn with_motion_less_the_first_frame_is_the_settled_one() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let (_, picture) = pictures().swap_remove(0);
        let room = (1280.0, 800.0);
        let first = frame_of(&picture, room, 0.0, true, &colors, &measure);
        let settled = frame_of(&picture, room, 12.0, true, &colors, &measure);
        let ops = |frame: &Frame| -> Vec<String> {
            frame.ops.iter().map(|op| format!("{op:?}")).collect()
        };
        // The idle light on the bridges moves even then; all else stands.
        let still = |frame: &Frame| -> Vec<String> {
            frame
                .ops
                .iter()
                .filter(|op| !matches!(op.what(), Thing::Light(_)))
                .map(|op| format!("{op:?}"))
                .collect()
        };
        assert_eq!(still(&first), still(&settled));
        assert!(!ops(&first).is_empty());
    }

    #[test]
    fn b_shows_the_building_and_back() {
        let (_, picture) = pictures().swap_remove(1);
        let root = folder("cli-rust");
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.shows(&root), "the command picture shows first");
        // Building fallback is retired: switch keeps the bespoke 3D picture.
        assert!(!state.switch(&root));
        assert!(state.shows(&root));
    }

    #[test]
    fn more_than_twenty_commands_page_with_the_right_arrow() {
        let root = unique("many");
        let _ = std::fs::remove_dir_all(&root);
        let mut main = String::from(
            "import click\nfrom lib import store\n\n@click.group()\ndef cli():\n    pass\n",
        );
        for n in 0..23 {
            main.push_str(&format!(
                "\n@cli.command(\"c{n:02}\")\ndef run_c{n:02}():\n    store.open_map()\n"
            ));
        }
        for (path, text) in [
            ("tool/main.py", main.as_str()),
            ("lib/__init__.py", ""),
            ("lib/store.py", "def open_map():\n    return {}\n"),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let picture = picture_of(&root, "many");
        let _ = std::fs::remove_dir_all(&root);
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let room = (1280.0, 800.0);
        let frame = frame_of(&picture, room, 12.0, true, &colors, &measure);
        assert_eq!(
            texts(&frame, |thing| matches!(thing, Thing::Sign(_))).len(),
            20
        );
        assert_eq!(
            said(&frame, Thing::Mark),
            "3 more commands aren't drawn here"
        );
        assert_eq!(
            said(&frame, Thing::KeyWords(ActionKey::OtherCommands)),
            "Next 3 commands"
        );
        assert_eq!(ActionKey::OtherCommands.label(), "→");

        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.next_commands(&root));
        let second = state.picture(&root).unwrap();
        let frame = frame_of(&second, room, 12.0, true, &colors, &measure);
        let signs = texts(&frame, |thing| matches!(thing, Thing::Sign(_)));
        assert_eq!(
            signs
                .iter()
                .map(|(text, _, _)| text.as_str())
                .collect::<Vec<_>>(),
            ["tool c20", "tool c21", "tool c22"]
        );
        assert_eq!(
            said(&frame, Thing::Mark),
            "20 more commands aren't drawn here"
        );
        assert_eq!(
            said(&frame, Thing::KeyWords(ActionKey::OtherCommands)),
            "First 20 commands"
        );
        assert!(state.next_commands(&root));
        assert_eq!(
            state
                .picture(&root)
                .unwrap()
                .commands
                .as_ref()
                .unwrap()
                .page,
            0
        );
    }

    #[test]
    fn go_mod_program_name_and_cobra_signs_use_full_command_path() {
        let root = unique("gh-cobra");
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            ("go.mod", "module github.com/cli/cli/v2\n\ngo 1.24\n"),
            (
                "pkg/cmd/root/root.go",
                r#"package root
import (
	"github.com/spf13/cobra"
	codespaceCmd "github.com/cli/cli/v2/pkg/cmd/codespace"
	repoCmd "github.com/cli/cli/v2/pkg/cmd/repo"
)
func NewCmdRoot() *cobra.Command {
	cmd := &cobra.Command{Use: "gh <command>"}
	cmd.AddCommand(codespaceCmd.NewCmdCodespace())
	cmd.AddCommand(repoCmd.NewCmdRepo())
	return cmd
}
"#,
            ),
            (
                "pkg/cmd/repo/repo.go",
                r#"package repo
import (
	"github.com/spf13/cobra"
	"github.com/cli/cli/v2/pkg/cmdutil"
	repoListCmd "github.com/cli/cli/v2/pkg/cmd/repo/list"
)
func NewCmdRepo() *cobra.Command {
	cmd := &cobra.Command{Use: "repo <command>"}
	cmdutil.AddGroup(cmd, "General", repoListCmd.NewCmdList())
	return cmd
}
"#,
            ),
            (
                "pkg/cmd/repo/list/list.go",
                r#"package list
import "github.com/spf13/cobra"
func NewCmdList() *cobra.Command {
	return &cobra.Command{Use: "list", RunE: func(cmd *cobra.Command, args []string) error { return nil }}
}
"#,
            ),
            (
                "pkg/cmd/codespace/root.go",
                r#"package codespace
import "github.com/spf13/cobra"
func NewCmdCodespace() *cobra.Command {
	root := &cobra.Command{Use: "codespace"}
	root.AddCommand(newListCmd())
	return root
}
"#,
            ),
            (
                "pkg/cmd/codespace/list.go",
                r#"package codespace
import "github.com/spf13/cobra"
func newListCmd() *cobra.Command {
	return &cobra.Command{Use: "list", RunE: func(cmd *cobra.Command, args []string) error { return nil }}
}
"#,
            ),
        ];
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        assert_eq!(program_name(&root, "go.mod").as_deref(), Some("cli"));
        let picture = picture_of(&root, "cli");
        let _ = std::fs::remove_dir_all(&root);
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let frame = frame_of(&picture, (1280.0, 800.0), 12.0, true, &colors, &measure);
        let signs: Vec<String> = texts(&frame, |thing| matches!(thing, Thing::Sign(_)))
            .into_iter()
            .map(|(text, _, _)| text)
            .collect();
        assert_eq!(signs, ["gh codespace list", "gh repo list"]);
    }

    #[test]
    fn two_cobra_tools_use_each_tools_own_program_name_on_signs() {
        let root = unique("two-cobra-signs");
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            ("go.mod", "module example.com/myrepo\n\ngo 1.24\n"),
            (
                "cmd/server/main.go",
                r#"package main
import "github.com/spf13/cobra"
func main() {
	root := &cobra.Command{Use: "server"}
	root.AddCommand(
		&cobra.Command{Use: "serve", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "migrate", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "seed", Run: func(cmd *cobra.Command, args []string) {}},
	)
	_ = root.Execute()
}
"#,
            ),
            (
                "cmd/worker/main.go",
                r#"package main
import "github.com/spf13/cobra"
func main() {
	root := &cobra.Command{Use: "worker"}
	root.AddCommand(
		&cobra.Command{Use: "run", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "status", Run: func(cmd *cobra.Command, args []string) {}},
	)
	_ = root.Execute()
}
"#,
            ),
        ];
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let picture = picture_of(&root, "myrepo");
        let _ = std::fs::remove_dir_all(&root);
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let frame = frame_of(&picture, (1280.0, 800.0), 12.0, true, &colors, &measure);
        let signs: Vec<String> = texts(&frame, |thing| matches!(thing, Thing::Sign(_)))
            .into_iter()
            .map(|(text, _, _)| text)
            .collect();
        assert_eq!(
            signs,
            [
                "server migrate",
                "worker run",
                "server seed",
                "server serve",
                "worker status",
            ]
        );
    }

    #[test]
    fn command_signs_stay_apart_at_narrow_and_wide_windows() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let picture = picture_of(&folder("und"), "und");
        for room in [
            (960.0, 660.0),
            (1100.0, 720.0),
            (1280.0, 800.0),
            (1424.0, 838.0),
            (1920.0, 1080.0),
        ] {
            let frame = frame_of(&picture, room, 12.0, true, &colors, &measure);
            let rects = sign_rects(&frame);
            assert_eq!(rects.len(), 20, "all 20 signs draw at {room:?}");
            for (i, a) in rects.iter().enumerate() {
                assert!(
                    a.origin.x >= 0.0
                        && a.origin.y >= 0.0
                        && a.origin.x + a.size.width <= room.0
                        && a.origin.y + a.size.height <= room.1,
                    "sign {i} off window at {room:?}: {a:?}"
                );
                for (j, b) in rects.iter().enumerate().skip(i + 1) {
                    assert!(
                        !overlap(a, b),
                        "signs {i} and {j} overlap at {room:?}: {a:?} vs {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn dimmed_command_signs_keep_readable_ink_contrast() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let picture = picture_of(&folder("cli-rust"), "cli-rust");
        let commands = picture.commands.as_ref().unwrap();
        let frame = frame_of(&picture, (1280.0, 800.0), 12.0, true, &colors, &measure);
        let view = frame.view.as_ref().unwrap();
        let places = sign_places(&picture.scene, view, &commands.pages[0].said, &measure);
        let mut ops = Vec::new();
        sign_ops(&mut ops, places, &commands.pages[0].said, &colors, &|_| {
            (0.25, 1.0)
        });
        let text_color = ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Text {
                    color,
                    what: Thing::Sign(_),
                    ..
                } => Some(*color),
                _ => None,
            })
            .expect("dimmed sign text drawn");
        assert!(
            text_color.l > 0.7 && text_color.a >= 0.5,
            "dimmed sign on dark canvas should use readable soft light ink, got {text_color:?}"
        );
    }
}
