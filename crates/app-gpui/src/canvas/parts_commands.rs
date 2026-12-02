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

use std::path::Path;

use gpui::{point, size, Bounds, FontWeight};
use und_core::commands::Commands;
use und_core::layout_parts::{BlockRef, GroundSide, PartsScene, SlabRef};
use und_core::view::GraphIndex;

use crate::canvas::parts_frame::{CodeSpot, FrameView, Measure, PartsColors, Piece};

/// The headline after the project's name.
pub const HEADLINE: &str = "is a command-line tool, each white sign is a command you can type";
/// The names of the two grounds.
pub const TOOL_NAME: &str = "the tool";
pub const LIBRARY_NAME: &str = "its library";

/// The size of a sign's words, and its height.
pub const SIGN_SIZE: f32 = 13.0;
pub const SIGN_HEIGHT: f32 = 22.0;
/// The room inside a sign on each side of its words.
const SIGN_PAD: f32 = 9.0;

/// The words of a command-line tool's picture.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandWords {
    /// What a person types to run the tool: `und`.
    pub program: String,
    /// The sign of each command, by slab of the tool's ground: `und scan`.
    pub signs: Vec<String>,
    /// Commands not drawn, because there were too many.
    pub left_out: usize,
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

impl CommandWords {
    /// The words of `scene` (`build_commands_scene` with the same
    /// `index` and `commands`).
    pub fn of(index: &GraphIndex, scene: &PartsScene, commands: &Commands, program: &str) -> Self {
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
        // Each slab of the tool's ground is one command; the bridges say
        // which (their `path` is the command's name).
        let command_of = |slab: usize| {
            scene
                .bridges
                .iter()
                .find(|bridge| bridge.from_slab == SlabRef { ground: 0, slab })
                .map(|bridge| bridge.path.as_str())
        };
        let mut names: Vec<&str> = Vec::new();
        for (slab, _) in tool.slabs.iter().enumerate() {
            let name = command_of(slab).map(str::to_string).or_else(|| {
                // A command with no bridge: the one drawn whose name no
                // bridge has.
                commands
                    .commands
                    .iter()
                    .filter(|command| command.first_library_file.is_none())
                    .map(|command| command.name.clone())
                    .find(|name| !names.contains(&name.as_str()))
            });
            names.push(Box::leak(name.unwrap_or_default().into_boxed_str()));
        }
        let signs = names
            .iter()
            .map(|name| format!("{program} {name}"))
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
            Some(OddNote {
                sign: format!("{program} {}", command.name),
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
            Piece::plain("is the odd one, its code is in", colors.text, size),
            Piece::plain(&odd.file, colors.warning, size).mono().whole(),
            Piece::plain(&odd.spot.said(), colors.accent, place)
                .mono()
                .on_new_row(),
        ]
    }

    /// Under the headline when commands were left out: "3 more commands
    /// are not drawn".
    pub fn left_out_words(&self) -> Option<String> {
        match self.left_out {
            0 => None,
            1 => Some("1 more command is not drawn".to_string()),
            n => Some(format!("{n} more commands are not drawn")),
        }
    }
}

/// A function's name as the code writes it: `Store.open` for a method,
/// `open_map` for a function.
fn code_name(index: &GraphIndex, node: usize) -> String {
    let id = &index.nodes()[node].id;
    id.rsplit_once('#')
        .map_or_else(|| index.nodes()[node].name.clone(), |(_, name)| name.to_string())
}

/// Where the sign of the command on slab `slab` of the tool's ground
/// stands: its right end at the far end of the block's roof, a little
/// above it, as on board A3. Signs of one picture stand on one line with
/// equal gaps, since their blocks do.
pub fn sign_bounds(
    scene: &PartsScene,
    view: &FrameView,
    words: &CommandWords,
    slab: usize,
    measure: &dyn Measure,
) -> Option<Bounds<f32>> {
    let ground = scene.grounds.first()?;
    if ground.side != GroundSide::Sends {
        return None;
    }
    let a = ground.slabs.get(slab)?.blocks.first()?.area;
    let text = words.signs.get(slab)?;
    let width = measure.width(text, SIGN_SIZE, FontWeight::NORMAL, true) + 2.0 * SIGN_PAD;
    // The middle of the roof's far edge.
    let far = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth);
    Some(Bounds {
        origin: point(far.x - width + SIGN_PAD, far.y - SIGN_HEIGHT - 2.0),
        size: size(width, SIGN_HEIGHT),
    })
}

/// The program's name as a person types it, from the tool part's
/// manifest: a Rust `[[bin]]`'s name, else the package's; the first of a
/// Python project's `[project.scripts]`, else its name; a `package.json`'s
/// `bin`, else its name. `None` when the manifest says none.
pub fn program_name(root: &Path, manifest: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(manifest)).ok()?;
    let file = manifest.rsplit('/').next().unwrap_or(manifest);
    match file {
        "Cargo.toml" => toml_value(&text, "[[bin]]", "name")
            .or_else(|| toml_value(&text, "[package]", "name")),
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
