//! The new picture of a project with a web app and a server: its state
//! between frames and what the mouse and the keys do to it.
//!
//! The frame itself is worked out in `parts_frame.rs` and painted by
//! `parts_paint.rs`. A project gets this picture when `build_parts` lays
//! it out; any other project keeps the building (`stack.rs`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{point, Bounds, Pixels, Point, Subscription};
use und_core::layout_parts::{build_parts, layout_general, BlockRef, PartsScene, SlabRef};
use und_core::requests::{requests_in_store, Requests};
use und_core::store::Store;
use und_core::view::GraphIndex;

use crate::anim::button::{ButtonBeat, ButtonTracker, ItemBeat, ItemTracker, Ms};
use crate::anim::motion::{Spring, LIGHT_TRIP, SPRING_NOTE_FOLLOW};
use crate::anim::wake::WakeTimer;
use crate::anim::{
    ease_out_cubic, lerp, spring_settle, CAMERA_GLIDE_MS, HOVER_GRACE_MS, LIGHT_TRAIL_SECS,
    PARALLAX_TRAIL_SECS, SINK_OUT_MS, VIEW_TRANSITION_SECS,
};
pub use crate::anim::{CLOSE_LEN, HIDE_LEN, LAND_LEN, LIFT_LEN, PRESS_DOWN};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_buttons::Glass;
pub(crate) use crate::canvas::parts_cache::CachedFrameKey;
use crate::canvas::parts_commands::{
    command_code_spans, parts_words, program_name, CommandCodeSpan, CommandWords,
};
use crate::canvas::parts_explain::{
    agent_overhead, out_of_date_from_store, Ended, ExplainRun, Polled, RunNow, Step,
};
use crate::canvas::parts_features::{ExplainedMode, FeatureWords, OutOfDate, Progress};
use crate::canvas::parts_follow::{
    change_way, command_ways, glide_width, lesson_way, walks_of, ways_of, Following, StopOn,
    WalkExplainView, Way, WaySource, WayStop,
};
use crate::canvas::parts_found::{FoundPlace, FoundState};
use crate::canvas::parts_frame::{
    frame_moves, ActionKey, FrameView, Hit, NoteOut, PartsMode, PartsWords, Target, FIRST_CAMERA,
};
use crate::canvas::stack::StackCamera;

/// The mouse may move this far between press and release and still click.
const CLICK_SLACK: f32 = 3.0;
/// Slightly wider slack on buttons (`Target::Key(_)`) so tiny pointer jitter
/// while clicking never turns a button click into a camera drag.
const BUTTON_CLICK_SLACK: f32 = 8.0;
/// Minimum pointer travel (Manhattan px) near a visible glass button/tray
/// before triggering a directional specular lighting update.
const GLASS_POINTER_NEAR_THRESHOLD_PX: f32 = 8.0;
/// Minimum pointer travel (Manhattan px) far from any glass button/tray
/// before updating subtle foreground parallax (at 18px across 1440px, parallax
/// shifts by ~0.1px — smooth without 120Hz full-tree rebuild storms).
const GLASS_POINTER_THRESHOLD_PX: f32 = 18.0;

/// The picture of one project: its layout, its words, and the way of
/// each bridge's request.
#[derive(Debug, Clone)]
pub struct PartsPicture {
    pub scene: PartsScene,
    pub words: PartsWords,
    /// By bridge: the way of its request, `None` when it cannot be
    /// followed.
    pub ways: Vec<Option<Way>>,
    /// Every request of the project, to find one by its words.
    pub requests: Requests,
    /// The picture by feature, when an agent explained the project.
    pub features: Option<FeaturePicture>,
    /// A command-line tool's picture: every page of its commands. The
    /// scene, words and ways above are those of the page shown.
    pub commands: Option<CommandsPicture>,
    /// True when this picture was built by the general bespoke layout
    /// (`layout_general`) for a codebase without web+server requests or CLI
    /// commands.
    pub general: bool,
    /// Someone else made the project's map (`Store::is_mine` is false):
    /// the picture says so and offers to start fresh.
    pub foreign: bool,
    /// The person's own map, made for the project in this other folder
    /// (`Store::made_for_folder`); `foreign` is set too.
    pub from_folder: Option<String>,
    /// Screenshots standing in the picture (board B7), loaded from the
    /// person's shelf when this map is theirs.
    pub screens: Vec<crate::canvas::screens::LoadedScreen>,
    /// True when the project has a web, phone, or desktop app part.
    #[allow(dead_code)]
    pub has_app: bool,
    /// Keys of shown features still missing a way after the last explain run
    /// stopped early (`und_core::explain::stopped_missing_ways`, issue #427).
    pub stopped_missing: Vec<String>,
}

/// True when the project holds a web, phone, or desktop app part (where B3's
/// changing fourth button prioritizes `S` "Add a screenshot" until a
/// screenshot exists).
fn has_app(index: &GraphIndex) -> bool {
    index.parts().iter().any(|part| {
        matches!(
            part.kind,
            und_core::parts::PartKind::WebApp
                | und_core::parts::PartKind::PhoneApp
                | und_core::parts::PartKind::DesktopApp
        )
    })
}

/// The pages of a command-line tool's picture (board A3), and the one
/// shown.
#[derive(Debug, Clone)]
pub struct CommandsPicture {
    pub pages: Vec<CommandPage>,
    pub page: usize,
}

/// One page of a command-line tool's commands.
#[derive(Debug, Clone)]
pub struct CommandPage {
    pub scene: PartsScene,
    pub words: PartsWords,
    pub said: CommandWords,
    pub ways: Vec<Option<Way>>,
    /// By slab of the tool's ground: the file and line range to show in the
    /// code tray when that command's block or sign is clicked.
    pub code_spans: Vec<Option<CommandCodeSpan>>,
}

/// True when the project is primarily a command-line tool (so the CLI commands
/// layout should be the main 3D picture). Returns `false` for hybrid multi-app
/// repositories (such as `und` itself, which contains a desktop app, CLI, and
/// core library) so the CLI view never hides a larger desktop/web/server app.
pub(crate) fn is_cli_primary(index: &GraphIndex) -> bool {
    use und_core::parts::PartKind;

    let mut cli_files = 0usize;
    let mut other_app_files = 0usize;
    let mut library_parts = 0usize;
    let mut library_files = 0usize;

    for (part_idx, part) in index.parts().iter().enumerate() {
        let count = index
            .files_of_part(part_idx)
            .iter()
            .filter(|&&f| {
                let node = &index.nodes()[f];
                let path = node.path.as_deref().unwrap_or(&node.id);
                !und_core::lang::is_test_path(path)
            })
            .count();
        if count == 0 {
            continue;
        }
        match part.kind {
            PartKind::CommandLine => cli_files += count,
            PartKind::DesktopApp
            | PartKind::WebApp
            | PartKind::PhoneApp
            | PartKind::Server
            | PartKind::MachineLearning
            | PartKind::Notebook => other_app_files += count,
            PartKind::Library | PartKind::Code => {
                library_parts += 1;
                library_files += count;
            }
            _ => {}
        }
    }

    if other_app_files > 0 {
        return false;
    }
    if library_parts >= 2 && cli_files > 0 && library_files > cli_files.saturating_mul(4) {
        return false;
    }
    true
}

/// True when a CLI command name or its source attributes mark it as an
/// internal/hidden hook command that should not clutter the user-facing CLI
/// pills (e.g. clap `#[command(hide = true)]`, Click/Typer `hidden=True`,
/// Cobra `Hidden: true`, or internal hook names like `prompt-pack`).
fn is_hidden_command_name(name: &str) -> bool {
    name.split_whitespace().any(|tok| {
        tok.starts_with('_')
            || matches!(
                tok,
                "prompt-pack" | "complete" | "__complete" | "__completeNoDesc"
            )
    })
}

fn hidden_command_names_from_source(
    root: &Path,
    facts: &[(String, und_core::model::FileFacts)],
) -> BTreeSet<String> {
    let mut hidden = BTreeSet::new();
    for (path, file_facts) in facts {
        if file_facts.commands.is_empty() {
            continue;
        }
        let source = std::fs::read_to_string(root.join(path)).ok();
        let lines: Vec<&str> = source
            .as_deref()
            .map(|text| text.lines().collect())
            .unwrap_or_default();
        for cmd in &file_facts.commands {
            if is_hidden_command_name(&cmd.name) {
                hidden.insert(cmd.name.clone());
                continue;
            }
            if lines.is_empty() || cmd.line == 0 {
                continue;
            }
            let idx = (cmd.line as usize).saturating_sub(1).min(lines.len() - 1);
            let start = idx.saturating_sub(6);
            let end = (idx + 2).min(lines.len() - 1);
            let window = &lines[start..=end];
            let marked_hidden = window.iter().any(|line| {
                let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
                compact.contains("hide=true")
                    || compact.contains(".hide(true)")
                    || compact.contains("hidden=True")
                    || compact.contains("Hidden:true")
            });
            if marked_hidden {
                hidden.insert(cmd.name.clone());
            }
        }
    }
    hidden
}

fn filter_hidden_commands(
    root: &Path,
    facts: &[(String, und_core::model::FileFacts)],
    commands: &mut und_core::commands::Commands,
) {
    let hidden = hidden_command_names_from_source(root, facts);
    if hidden.is_empty()
        && !commands
            .commands
            .iter()
            .any(|c| is_hidden_command_name(&c.name))
    {
        return;
    }
    let old_odd = commands.odd_one;
    let mut new_odd = None;
    let mut kept = Vec::with_capacity(commands.commands.len());
    for (idx, cmd) in commands.commands.drain(..).enumerate() {
        if hidden.contains(&cmd.name) || is_hidden_command_name(&cmd.name) {
            continue;
        }
        if old_odd == Some(idx) {
            new_odd = Some(kept.len());
        }
        kept.push(cmd);
    }
    commands.commands = kept;
    commands.odd_one = new_odd;
}

/// Reads about twelve lines of source around 1-based `line` from `root/path`.
fn general_code_around(root: Option<&Path>, path: &str, line: u32) -> Vec<(u32, String)> {
    let Some(root) = root else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(root.join(path)) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let count = lines.len() as u32;
    if count == 0 {
        return Vec::new();
    }
    const CODE_LINES: u32 = 12;
    const CODE_BEFORE: u32 = 4;
    let mut first = line.saturating_sub(CODE_BEFORE).max(1);
    let last = (first + CODE_LINES - 1).min(count);
    if last + 1 - first < CODE_LINES {
        first = (last + 1).saturating_sub(CODE_LINES).max(1);
    }
    (first..=last)
        .map(|number| {
            let text = lines[number as usize - 1].replace('\t', "    ");
            (number, text.trim_end().to_string())
        })
        .collect()
}

/// Builds interactive cross-part walkthrough ways for each bridge of a
/// `layout_general` scene so multi-part repositories always offer a clickable
/// `"See what happens"` tour across their real code links.
fn general_ways(
    index: &GraphIndex,
    scene: &PartsScene,
    words: &PartsWords,
    root: Option<&Path>,
) -> Vec<Option<Way>> {
    use und_core::layout_parts::GroundSide;
    use und_core::request_chain::Leads;

    // Only attach cross-part tour ways for real multi-part or multi-module
    // repositories (>= 2 distinct real parts, or >= 3 clustered grounds).
    // Small single-part no-server projects keep Way 1 leading cleanly into
    // Story / Explain.
    let distinct_parts: BTreeSet<usize> = scene.grounds.iter().map(|g| g.part).collect();
    if distinct_parts.len() < 2 && scene.grounds.len() < 3 {
        return Vec::new();
    }

    let nodes = index.nodes();
    scene
        .bridges
        .iter()
        .enumerate()
        .map(|(b, bridge)| {
            let from_node = bridge.from.function.unwrap_or(bridge.from.file);
            let to_node = bridge.to.function.unwrap_or(bridge.to.file);
            let from_path = nodes[bridge.from.file]
                .path
                .clone()
                .unwrap_or_else(|| nodes[bridge.from.file].id.clone());
            let to_path = nodes[bridge.to.file]
                .path
                .clone()
                .unwrap_or_else(|| nodes[bridge.to.file].id.clone());
            let from_name = nodes[from_node].name.clone();
            let to_name = nodes[to_node].name.clone();
            let from_part = words
                .grounds
                .get(bridge.from_slab.ground)
                .cloned()
                .unwrap_or_else(|| "this part".to_string());
            let to_part = words
                .grounds
                .get(bridge.to_block.ground)
                .cloned()
                .unwrap_or_else(|| "the other part".to_string());

            let from_on = bridge
                .from_block
                .map(StopOn::Block)
                .unwrap_or(StopOn::Slab(bridge.from_slab));
            let to_on = StopOn::Block(bridge.to_block);
            let from_starts = bridge.from_block.is_some_and(|at| scene.block(at).starts);

            let from_said = if from_name == to_name {
                format!("{from_part} connects to {to_part} through {from_name}")
            } else {
                format!("{from_part} calls {to_name} in {to_part} from {from_name}")
            };
            let to_said = format!("this is {to_name} in {to_part}");

            let stops = vec![
                WayStop {
                    node: from_node,
                    name: from_name,
                    path: from_path.clone(),
                    line: bridge.from.line,
                    last: bridge.from.line,
                    leads: Leads::Sends,
                    side: Some(GroundSide::Sends),
                    on: from_on,
                    code: general_code_around(root, &from_path, bridge.from.line),
                    diff_kinds: Vec::new(),
                    change: None,
                    said: Some(from_said),
                    notes: Vec::new(),
                },
                WayStop {
                    node: to_node,
                    name: to_name,
                    path: to_path.clone(),
                    line: bridge.to.line,
                    last: bridge.to.line,
                    leads: Leads::Answers,
                    side: Some(GroundSide::Answers),
                    on: to_on,
                    code: general_code_around(root, &to_path, bridge.to.line),
                    diff_kinds: Vec::new(),
                    change: None,
                    said: Some(to_said),
                    notes: Vec::new(),
                },
            ];

            Some(Way {
                source: WaySource::Request(b),
                title: bridge.path.clone(),
                about: None,
                from_start: from_starts,
                stops,
                stages: Vec::new(),
                agent: None,
            })
        })
        .collect()
}

impl CommandsPicture {
    /// The pages of the commands of the project in `index`, when the scan
    /// found at least two commands of a command-line tool. The program's
    /// name on the signs is the one its manifest gives, else its part's
    /// folder name, else the project's.
    pub fn of(index: &GraphIndex, store: &Store, project: &str, root: &Path) -> Option<Self> {
        let facts: Vec<(String, und_core::model::FileFacts)> = store
            .cached_files()
            .ok()?
            .into_iter()
            .filter_map(|(path, file)| Some((path, serde_json::from_str(&file.facts_json).ok()?)))
            .collect();
        let mut commands = und_core::commands::commands_from_facts(index, &facts);
        filter_hidden_commands(root, &facts, &mut commands);
        let first = commands.commands.first()?;
        let part = &index.parts()[first.handler.part];
        let folder = part.folder.rsplit('/').find(|name| !name.is_empty());
        let program = commands
            .program
            .clone()
            .or_else(|| {
                part.manifest
                    .as_deref()
                    .and_then(|manifest| program_name(root, manifest))
            })
            .or_else(|| {
                folder
                    .filter(|name| !matches!(*name, "pkg" | "src" | "cmd" | "internal" | "lib"))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| project.to_string());
        let pages = (0..und_core::layout_commands::pages(&commands))
            .map(|page| {
                let scene =
                    und_core::layout_commands::build_commands_page(index, &commands, page).ok()?;
                let words = parts_words(index, &scene, project);
                let said = CommandWords::of(index, &scene, &commands, &program, page);
                let ways = command_ways(index, &scene, &commands, page, &said.signs, Some(root));
                let code_spans = command_code_spans(index, &commands, &facts, page);
                Some(CommandPage {
                    scene,
                    words,
                    said,
                    ways,
                    code_spans,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { pages, page: 0 })
    }
}

/// The picture of a project by what it does (board B3), from the
/// features an agent stored, and the way through each feature.
#[derive(Debug, Clone)]
pub struct FeaturePicture {
    pub scene: PartsScene,
    pub words: PartsWords,
    pub said: FeatureWords,
    /// The way through each feature, by feature (`Explained::features`).
    pub walks: Vec<Way>,
    /// The look it is drawn in: the recipe's, or strips when that look
    /// does not fit the project (`parts_looks::feature_scene`).
    pub look: und_core::explain::Arrangement,
    /// Each feature's way as a line, for a recipe with `ways: lines`
    /// (`ways_lines`).
    pub lines: Vec<crate::canvas::ways_lines::WayLine>,
}

impl FeaturePicture {
    /// The picture by feature of `explained`. `None` when the project
    /// does not fit it.
    pub fn of(
        index: &GraphIndex,
        requests: &Requests,
        explained: &und_core::explain::Explained,
        project: &str,
        root: Option<&Path>,
    ) -> Option<Self> {
        // The names are measured before any window exists: an estimate on
        // the wide side, so they keep their room.
        let measure = crate::canvas::parts_features::WideMeasure;
        let depth = |feature: &und_core::explain::Feature| {
            crate::canvas::parts_features::name_depth(feature, &measure)
        };
        // In the look the recipe says (`parts_looks`).
        let (look, scene) =
            crate::canvas::parts_looks::feature_scene(index, requests, explained, &depth);
        if scene.grounds.is_empty() {
            return None;
        }
        let walks = walks_of(index, &scene, explained, root);
        Some(Self {
            words: PartsWords::of(index, &scene, project),
            said: FeatureWords::of(index, &scene, explained),
            lines: crate::canvas::ways_lines::lines_of(index, &scene, explained, &walks),
            walks,
            scene,
            look,
        })
    }

    /// The feature the main key walks: the recipe's lead, when it has a
    /// way.
    pub fn lead(&self) -> Option<usize> {
        let explained = &self.said.explained;
        let lead = explained
            .features
            .iter()
            .position(|feature| feature.key == explained.recipe.lead)
            .unwrap_or(0);
        self.walks
            .get(lead)
            .filter(|walk| !walk.stops.is_empty())
            .map(|_| lead)
    }

    /// The feature of ground `g`. The check pictures use it; the app
    /// selects a feature by its ground (`parts_edit`).
    #[cfg(test)]
    pub fn feature_of(&self, g: usize) -> Option<usize> {
        self.scene.grounds.get(g)?.feature
    }

    /// The feature of the strip in place `number` (1 is the back one).
    pub fn feature_at(&self, number: usize) -> Option<usize> {
        self.scene
            .grounds
            .iter()
            .filter_map(|ground| ground.feature)
            .nth(number.checked_sub(1)?)
    }
}

impl PartsPicture {
    /// The picture of a project, from its requests. `None` when the
    /// project does not fit it. `root` is the project's folder, to read
    /// the code the reading panel shows.
    pub fn of(
        index: &GraphIndex,
        requests: &Requests,
        project: &str,
        root: Option<&Path>,
    ) -> Option<Self> {
        let scene = build_parts(index, requests).ok()?;
        let words = PartsWords::of(index, &scene, project);
        let ways = ways_of(index, &scene, requests, root);
        Some(Self {
            scene,
            words,
            ways,
            requests: requests.clone(),
            features: None,
            commands: None,
            general: false,
            foreign: false,
            from_folder: None,
            screens: Vec::new(),
            has_app: has_app(index),
            stopped_missing: Vec::new(),
        })
    }

    /// The picture of a command-line tool, at its first page.
    pub fn of_commands(
        index: &GraphIndex,
        store: &Store,
        requests: &Requests,
        project: &str,
        root: &Path,
    ) -> Option<Self> {
        let commands = CommandsPicture::of(index, store, project, root)?;
        let page = commands.pages[0].clone();
        Some(Self {
            scene: page.scene,
            words: page.words,
            ways: page.ways,
            requests: requests.clone(),
            features: None,
            commands: Some(commands),
            general: false,
            foreign: false,
            from_folder: None,
            screens: Vec::new(),
            has_app: has_app(index),
            stopped_missing: Vec::new(),
        })
    }

    /// The same picture at page `page` of its commands. `None` when it is
    /// not a command-line tool's picture or has no such page.
    pub fn at_commands_page(&self, page: usize) -> Option<Self> {
        let mut commands = self.commands.clone()?;
        let shown = commands.pages.get(page)?.clone();
        commands.page = page;
        Some(Self {
            scene: shown.scene,
            words: shown.words,
            ways: shown.ways,
            requests: self.requests.clone(),
            features: self.features.clone(),
            commands: Some(commands),
            general: self.general,
            foreign: self.foreign,
            from_folder: self.from_folder.clone(),
            screens: self.screens.clone(),
            has_app: self.has_app,
            stopped_missing: self.stopped_missing.clone(),
        })
    }

    /// This picture with its picture by feature made again from
    /// `explained`: the picture while a block is carried. `None` when it
    /// does not fit.
    pub fn with_features(
        &self,
        index: &GraphIndex,
        explained: &und_core::explain::Explained,
        project: &str,
        root: &Path,
    ) -> Option<Self> {
        let features = FeaturePicture::of(index, &self.requests, explained, project, Some(root))?;
        let mut picture = self.clone();
        if !picture.has_exact() {
            // A picture with no exact one is the picture by feature.
            picture.scene = features.scene.clone();
            picture.words = features.words.clone();
        }
        picture.features = Some(features);
        Some(picture)
    }

    /// The picture of a scanned project, from the requests its store
    /// keeps, its command-line tool's commands, or the features an agent
    /// stored when the exact picture does not fit.
    pub fn from_store(
        index: &GraphIndex,
        store: &Store,
        project: &str,
        root: &Path,
    ) -> Option<Self> {
        let shelf = crate::canvas::screens::app_shelf();
        Self::from_store_with_shelf(index, store, project, root, shelf.as_ref())
    }

    /// The general bespoke 3D picture for any codebase with at least one file
    /// when web+server requests, CLI commands, and stored features do not
    /// apply.
    pub fn of_general(
        index: &GraphIndex,
        requests: &Requests,
        project: &str,
        root: Option<&Path>,
    ) -> Option<Self> {
        let scene = layout_general(index)?;
        let words = PartsWords::of(index, &scene, project);
        let ways = general_ways(index, &scene, &words, root);
        Some(Self {
            scene,
            words,
            ways,
            requests: requests.clone(),
            features: None,
            commands: None,
            general: true,
            foreign: false,
            from_folder: None,
            screens: Vec::new(),
            has_app: has_app(index),
            stopped_missing: Vec::new(),
        })
    }

    /// `from_store` reading screenshots from `shelf` when provided (skipping
    /// cleanly on foreign maps per `trust::NotYours`).
    pub fn from_store_with_shelf(
        index: &GraphIndex,
        store: &Store,
        project: &str,
        root: &Path,
        shelf: Option<&und_core::screens::Shelf>,
    ) -> Option<Self> {
        let requests = requests_in_store(index, store).unwrap_or_default();
        let screens = shelf
            .map(|shelf| crate::canvas::screens::load_screens(index, store, shelf))
            .unwrap_or_default();
        // A project with no web app and server may be a command-line tool —
        // only pick the pure CLI commands layout when CLI commands are the
        // primary part of the repo (never let a secondary CLI hide a desktop,
        // web, mobile, or server app).
        if let Some(mut picture) = Self::of(index, &requests, project, Some(root)).or_else(|| {
            is_cli_primary(index)
                .then(|| Self::of_commands(index, store, &requests, project, root))
                .flatten()
        }) {
            if let Ok(Some(explained)) = store.explained() {
                picture.features =
                    FeaturePicture::of(index, &requests, &explained, project, Some(root));
            }
            picture.foreign = !store.is_mine();
            picture.from_folder = store.made_for_folder().map(str::to_string);
            picture.screens = screens;
            picture.stopped_missing = if store.is_mine() {
                und_core::explain::stopped_missing_ways(store).unwrap_or_default()
            } else {
                Vec::new()
            };
            return Some(picture);
        }
        if let Some(mut picture) = Self::by_feature_from_store(index, store, project, root) {
            picture.screens = screens;
            return Some(picture);
        }
        // Any remaining codebase (libraries, single-folder apps, workspaces
        // without HTTP links) gets the general bespoke 3D picture instead of
        // falling back to the old building.
        let mut picture = Self::of_general(index, &requests, project, Some(root))?;
        picture.foreign = !store.is_mine();
        picture.from_folder = store.made_for_folder().map(str::to_string);
        picture.screens = screens;
        picture.stopped_missing = if store.is_mine() {
            und_core::explain::stopped_missing_ways(store).unwrap_or_default()
        } else {
            Vec::new()
        };
        Some(picture)
    }

    /// The picture of a scanned project that the exact picture does not
    /// fit (one with no server), when an agent explained it: the picture
    /// by feature, laid out as areas, and nothing to show in its place.
    /// `None` when no features are stored.
    pub fn by_feature_from_store(
        index: &GraphIndex,
        store: &Store,
        project: &str,
        root: &Path,
    ) -> Option<Self> {
        let requests = requests_in_store(index, store).ok()?;
        let explained = store.explained().ok()??;
        let features = FeaturePicture::of(index, &requests, &explained, project, Some(root))?;
        let screens = crate::canvas::screens::app_shelf()
            .map(|shelf| crate::canvas::screens::load_screens(index, store, &shelf))
            .unwrap_or_default();
        let stopped_missing = if store.is_mine() {
            und_core::explain::stopped_missing_ways(store).unwrap_or_default()
        } else {
            Vec::new()
        };
        Some(Self {
            scene: features.scene.clone(),
            words: features.words.clone(),
            ways: Vec::new(),
            requests,
            features: Some(features),
            commands: None,
            general: false,
            foreign: !store.is_mine(),
            from_folder: store.made_for_folder().map(str::to_string),
            screens,
            has_app: has_app(index),
            stopped_missing,
        })
    }

    /// True when the picture has an exact picture to show in place of the
    /// picture by feature.
    pub fn has_exact(&self) -> bool {
        !crate::canvas::parts_features::by_feature(&self.scene)
    }

    /// The way `at` points to.
    pub fn way(&self, at: WayAt) -> Option<&Way> {
        match at {
            WayAt::Request(bridge) => self.ways.get(bridge)?.as_ref(),
            WayAt::Feature(feature) => self.features.as_ref()?.walks.get(feature),
            WayAt::Lesson | WayAt::Change => None,
        }
    }

    /// The first bridge whose request can be followed.
    pub fn first_way(&self) -> Option<usize> {
        self.ways.iter().position(Option::is_some)
    }
}

/// Which way is followed: a request's, by bridge, a feature's, by its
/// place in `Explained::features`, a file's stored lesson, or a git change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WayAt {
    Request(usize),
    Feature(usize),
    Lesson,
    Change,
}

/// What a key does on the screens of the picture by feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureKey {
    /// Presses this key of the row.
    Press(ActionKey),
    /// A number key: walks this feature, with no key on screen.
    Walk(usize),
    /// The key does nothing here.
    Nothing,
}

/// Cached "lights on" state (board C2) for the open project, rebuilt when
/// the project opens, rescans, or the person explains a feature.
#[derive(Clone, Debug)]
pub struct LightsCache {
    pub lights: und_core::lights::Lights,
    pub paragraph: und_core::lights::Paragraph,
    pub view: crate::canvas::lights::LightsView,
}

impl LightsCache {
    /// Computes the lights view and spoken paragraph for `picture` using
    /// `understood` and any agent edits recorded in the project's trail.
    pub fn of(
        root: &Path,
        index: &GraphIndex,
        picture: &PartsPicture,
        understood: &und_core::catchup::Understood,
    ) -> Option<Self> {
        let explained = &picture.features.as_ref()?.said.explained;
        let trail = understood
            .explanations
            .values()
            .map(|said| said.at_ms)
            .min()
            .and_then(|since| {
                let path = und_core::trail::Trail::default_path(root);
                path.is_file().then_some(())?;
                und_core::trail::Trail::of_project(root)
                    .ok()
                    .flatten()?
                    .edits_since(since)
                    .ok()
            })
            .unwrap_or_default();
        let lights =
            und_core::lights::lights(index, &picture.requests, explained, understood, &trail);
        let paragraph = und_core::lights::say_out_loud(index, explained, &lights, understood);
        let view = crate::canvas::lights::LightsView::of(index, explained, &lights, &paragraph);
        Some(Self {
            lights,
            paragraph,
            view,
        })
    }
}

/// A place on the bespoke 3D `PartsScene` targeted by Story, Quiz, Changes,
/// or Catch-Up focus modes: exact block first, else file slab, else parent
/// ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusTarget {
    Block(BlockRef),
    Slab(SlabRef),
    Ground(usize),
}

/// Story tab highlight state mapped onto the bespoke 3D picture.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StoryFocus {
    pub step: usize,
    pub blocks: Vec<BlockRef>,
    pub slabs: Vec<SlabRef>,
    pub grounds: Vec<usize>,
    pub bridges: Vec<usize>,
    /// Gently frame toward the highlighted targets when true (Stops 3–5).
    pub frame_targets: bool,
    /// Highlight every ground rim cleanly (Stop 2: "what it's made of").
    pub highlight_all_grounds: bool,
}

/// Visual accent for a file marked on the Changes tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeAccent {
    Edited,
    Added,
    Affected,
}

/// One changed, added, or affected file anchored onto the bespoke 3D scene.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeMark {
    pub path: String,
    pub accent: ChangeAccent,
    pub selected: bool,
    pub target: FocusTarget,
}

/// Changes tab highlight state mapped onto the bespoke 3D picture.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ChangesFocus {
    pub marks: Vec<ChangeMark>,
}

/// Visual state of an A/B/C/D Quiz choice badge on the bespoke 3D picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceVisual {
    Neutral,
    Correct,
    Wrong,
}

/// One A/B/C/D Quiz choice anchored onto the bespoke 3D picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuizChoiceMark {
    pub index: usize,
    pub letter: char,
    pub target: FocusTarget,
    pub visual: ChoiceVisual,
}

/// Quiz tab (and Catch-Up question) highlight state on the bespoke 3D picture.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct QuizFocus {
    pub subject: Option<FocusTarget>,
    pub choices: Vec<QuizChoiceMark>,
    pub answered: bool,
}

/// Catch-Up flow highlight state on the bespoke 3D picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatchUpFocus {
    Stop {
        target: Option<FocusTarget>,
    },
    Question(QuizFocus),
    End {
        known_blocks: Vec<BlockRef>,
        known_slabs: Vec<SlabRef>,
        known_grounds: Vec<usize>,
    },
}

/// Non-Map workspace tab focus state rendered on the bespoke 3D `Parts`
/// canvas. When `Some`, Map-only chrome (headline, floating action buttons,
/// notes, code tray) is suppressed so the tab's side sheet owns controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabFocus {
    Story(StoryFocus),
    Changes(ChangesFocus),
    Quiz(QuizFocus),
    CatchUp(CatchUpFocus),
}

/// Maps a file path or node id onto the bespoke 3D scene: exact block/slab
/// first (using `parts_found::place_on` / `words.file_ids`), falling back to
/// its parent ground when the file is not a curated slab.
pub fn focus_target_for_file(
    scene: &PartsScene,
    words: &PartsWords,
    index: &GraphIndex,
    file_or_node_id: &str,
) -> Option<FocusTarget> {
    if scene.grounds.is_empty() {
        return None;
    }
    if let Some(node) = index.node_index(file_or_node_id) {
        match crate::canvas::parts_found::place_on(scene, index, node) {
            StopOn::Block(b) => return Some(FocusTarget::Block(b)),
            StopOn::Slab(s) => {
                if !scene.slab(s).blocks.is_empty() {
                    return Some(FocusTarget::Block(BlockRef {
                        ground: s.ground,
                        slab: s.slab,
                        block: 0,
                    }));
                }
                return Some(FocusTarget::Slab(s));
            }
            StopOn::Nowhere => {}
        }
    }
    // Match against slab file ids directly (handles path strings cleanly).
    for (g, ids) in words.file_ids.iter().enumerate() {
        if let Some(s) = ids.iter().position(|id| id == file_or_node_id) {
            if let Some(slab) = scene.grounds.get(g).and_then(|gr| gr.slabs.get(s)) {
                if !slab.blocks.is_empty() {
                    return Some(FocusTarget::Block(BlockRef {
                        ground: g,
                        slab: s,
                        block: 0,
                    }));
                }
                return Some(FocusTarget::Slab(SlabRef { ground: g, slab: s }));
            }
        }
    }
    // Fall back to the parent ground matching the file's directory/part.
    let path_str = index
        .node_index(file_or_node_id)
        .and_then(|n| index.file_of(n))
        .and_then(|f| index.nodes()[f].path.as_deref())
        .unwrap_or(file_or_node_id);
    // Prefer a ground whose name appears as a path segment (for general
    // directory-grouped layouts where all grounds share `part == 0`).
    let segs: Vec<&str> = path_str.split('/').filter(|s| !s.is_empty()).collect();
    if let Some(g) = scene.grounds.iter().position(|ground| {
        let lower = ground.name.to_lowercase();
        segs.iter().any(|seg| seg.eq_ignore_ascii_case(&lower))
    }) {
        return Some(FocusTarget::Ground(g));
    }
    if let Some(part) = index
        .node_index(file_or_node_id)
        .and_then(|n| index.file_of(n))
        .and_then(|f| index.part_number_of(f))
    {
        if let Some(g) = scene.grounds.iter().position(|ground| ground.part == part) {
            return Some(FocusTarget::Ground(g));
        }
    }
    Some(FocusTarget::Ground(0))
}

/// The person's own words typed at the last stop of a feature's walk
/// (board B4 -> C2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WalkExplain {
    /// What the person has typed so far.
    pub typing: String,
    /// Why the sentence was not kept (`BadSentence`), until the next key.
    pub refused: Option<String>,
}

/// What is chosen on the picture at one moment (`PartsState::mode_now`).
#[derive(Debug, Clone, Default)]
pub struct ModeNow {
    pub selected: Option<Target>,
    /// The followed way, the stop, seconds since the step, and the stop
    /// before.
    pub follow: Option<(WayAt, usize, f32, Option<usize>)>,
    /// How far the followed stop's code is scrolled in rows (for long lesson
    /// parts).
    pub follow_scroll: usize,
    /// Hides the bottom walk code tray during conceptual feature walkthroughs
    /// until `"Show code"` is toggled on.
    pub hide_walk_tray: bool,
    /// The file lesson way being walked (`WayAt::Lesson`), when active.
    pub lesson_way: Option<Rc<Way>>,
    /// The change way being walked (`WayAt::Change`), when active.
    pub change_way: Option<Rc<Way>>,
    /// The action for the currently open block's file (such as `WalkFile`),
    /// placed leftmost in the key row.
    pub file_key: Option<ActionKey>,
    /// The followed way changed with a saved file: the sentence that says
    /// so.
    pub walk_changed: Option<&'static str>,
    /// `Some(true)` while the picture by feature shows, `Some(false)`
    /// while the exact picture shows in its place.
    pub by_feature: Option<bool>,
    /// The width the picture glides from, and how far it is.
    pub reframe: Option<(f32, f32)>,
    /// The requests are followed one after the other, and one more comes
    /// after this one.
    pub next_request: bool,
    /// A previous request or command comes before this one in the sequence.
    pub prev_request: bool,
    /// Following a sequence of commands or a tour of requests, so the tray
    /// keeps one steady size across all of them.
    pub in_sequence: bool,
    /// The places that match typed words.
    pub found: Option<Rc<FoundState>>,
    /// The walked feature, and how far the view has come to frame its
    /// stops: 0 is the whole picture, 1 the stops. It glides in when the
    /// walk begins and back out when it ends.
    pub walk_view: Option<(WayAt, usize, f32)>,
    /// The person's agent is offered, at work or failed.
    pub run: Option<RunNow>,
    /// The feature selected on the picture by feature, with its typed
    /// name.
    pub edit: Option<crate::canvas::parts_edit::FeatureEdit>,
    /// A feature being hidden: its ground, and how far it has sunk.
    pub hiding: Option<(usize, f32)>,
    /// The name of the feature the person hid last, while the picture by
    /// feature shows.
    pub hid: Option<String>,
    /// After a feature was hidden: the picture before, and how far the
    /// others have come from their old places.
    pub closing: Option<(Rc<PartsPicture>, f32)>,
    /// Seconds since the carried block was lifted, and since a block was
    /// put down (`PartsState::lift_times`).
    pub lift_times: (Option<f32>, Option<f32>),
    /// While a block is carried and lands: the pictures the view is
    /// fitted to all at once.
    pub held: Option<Vec<Rc<PartsPicture>>>,
    pub carrying: bool,
    /// What the pointer is doing to each button it touched lately.
    pub buttons: Vec<(ActionKey, ButtonBeat)>,
    /// What the pointer is doing to each non-button canvas item (block,
    /// bridge, feature name, word, screenshot) it touched lately.
    pub items: Vec<(Target, ItemBeat)>,
    /// Smooth look/view transition: old picture, whether it was by-feature,
    /// and eased progress `0.0..1.0` (`exact <-> by-feature`,
    /// `strips <-> islands <-> building`).
    pub transition: Option<(Rc<PartsPicture>, bool, f32)>,
    /// Grounds on the picture by feature whose feature has no walk yet.
    pub walkless_grounds: Vec<usize>,
    /// The feature the pointer is on (`PartsState::hover_feature`).
    pub hover_feature: Option<usize>,
    /// How far its buttons have grown out of their drop (`None`: fully).
    pub hover_morph: Option<f32>,
    /// The pointer is on a block, bridge or feature's name that a click
    /// would do nothing to: it does not light up.
    pub pointed_inert: bool,
    /// Seconds since following began, and the way and stop that ended with
    /// seconds since: how the code tray moves.
    pub tray: (Option<f32>, Option<(WayAt, usize, f32)>),
    /// A clicked block's code in the tray: the code, its scroll in rows,
    /// seconds since it opened or began to close, and whether it closes.
    pub block_code: Option<(Rc<crate::canvas::parts_tray::BlockCode>, usize, f32, bool)>,
    /// The light and the parallax (`PartsState::glass_now`).
    pub glass: Glass,
    /// "What it does" brings the offer of the agent back
    /// (`PartsState::offers_again`).
    pub offer_back: bool,
    /// "Start fresh" was pressed once: the row asks "Yes, start fresh".
    pub fresh_asked: bool,
    /// Board C2 ("lights on") is active on the picture by feature.
    pub lights_on: bool,
    /// Seconds since the person entered "lights on".
    pub lights_since: Option<f32>,
    /// Cached lights data for the open project's features.
    pub lights: Option<Rc<LightsCache>>,
    /// At the last stop of a feature's walk: the inline typed explanation.
    pub walk_explain: Option<WalkExplain>,
    /// Point-at-code state while adding a screenshot (#285).
    pub pending_screen: Option<crate::canvas::screens::PendingScreen>,
    /// Project screenshot candidate picker (#286).
    pub candidate_picker: Option<crate::canvas::screens::CandidatePicker>,
    /// Warning sentence shown next to the action row when a screenshot is refused (#285).
    pub screen_warning: Option<String>,
    /// How many shown features still lack a way after an earlier explain
    /// run stopped early (issue #427).
    pub stopped_missing: usize,
    /// `Continue` can finish the missing ways (`stopped_missing > 0`, an
    /// agent is chosen, and the map is ours).
    pub can_continue: bool,
    /// `true` right after a project explain/continue/update run finishes
    /// cleanly (issue #598).
    pub just_saved: bool,
    /// Non-Map workspace tab focus state (Story, Quiz, Changes, Catch-Up).
    pub tab_focus: Option<Rc<TabFocus>>,
    /// True when the active walkthrough stop's warning/note pill is expanded.
    pub walk_warning_expanded: bool,
    /// Previous `on_left` side per note slot (`NoteKind::index`) for side hysteresis.
    pub note_sides: [Option<bool>; 3],
    /// True while the user is actively orbiting/dragging the 3D scene.
    pub orbiting: bool,
    /// Spring-damped previous resting origins for expanded 3D visual cards.
    pub screen_anchors: Vec<(i64, Pt)>,
}

/// How high a selected block stands, as a share of a lifted one's
/// height.
pub const SELECTED_LIFT: f32 = 0.22;

/// How high the selected block stands now: lifted while carried (rising
/// over `LIFT_LEN`), else at `SELECTED_LIFT`, landing there with a small
/// overshoot after it was put down. With less motion it jumps.
pub(crate) fn lift_share(
    carrying: bool,
    (lifted, landed): (Option<f32>, Option<f32>),
    rm: bool,
) -> f32 {
    if carrying {
        return match lifted {
            Some(s) if !rm => {
                let share = crate::anim::ease_out_cubic((s / LIFT_LEN.as_secs_f32()).min(1.0));
                SELECTED_LIFT + (1.0 - SELECTED_LIFT) * share
            }
            _ => 1.0,
        };
    }
    match landed {
        Some(s) if !rm => {
            let share = crate::anim::motion::ease_out_back((s / LAND_LEN.as_secs_f32()).min(1.0));
            SELECTED_LIFT + (1.0 - SELECTED_LIFT) * (1.0 - share)
        }
        _ => SELECTED_LIFT,
    }
}

/// How far the view has glided to the fit it holds while a block is
/// carried: in as the block rises, out as it lands. With less motion it
/// is there at once.
pub(crate) fn held_share(
    carrying: bool,
    (lifted, landed): (Option<f32>, Option<f32>),
    rm: bool,
) -> f32 {
    let curve =
        |s: f32, len: Duration| crate::anim::ease_out_cubic((s / len.as_secs_f32()).min(1.0));
    match (carrying, rm) {
        (true, true) => 1.0,
        (true, false) => lifted.map_or(1.0, |s| curve(s, LIFT_LEN)),
        (false, true) => 0.0,
        (false, false) => landed.map_or(0.0, |s| 1.0 - curve(s, LAND_LEN)),
    }
}

impl ModeNow {
    /// The frame's view of it, for `picture` at `width`.
    pub fn with<'a>(
        &'a self,
        picture: &'a PartsPicture,
        width: f32,
        reduce_motion: bool,
    ) -> PartsMode<'a> {
        let way_of = |at: WayAt| -> Option<&'a Way> {
            match at {
                WayAt::Lesson => self.lesson_way.as_deref(),
                WayAt::Change => self.change_way.as_deref(),
                _ => picture.way(at),
            }
        };
        let following = self.follow.and_then(|(at, stop, since, came_from)| {
            Some(Following {
                way: way_of(at)?,
                stop,
                since,
                came_from,
            })
        });
        let features = picture
            .features
            .as_ref()
            .filter(|_| self.by_feature == Some(true));
        // While the agent works: the exact picture, dim, until its
        // features are stored, then the picture by feature filling in.
        let active_run = self.run.as_ref().filter(|run| run.out_of_date.is_none());
        let out_of_date = self.run.as_ref().and_then(|run| run.out_of_date.as_ref());
        let working = active_run.and_then(|run| Some((run, run.progress()?)));
        let lights_active = self.lights_on && self.follow.is_none();
        let explained = match (working, features) {
            (Some((run, progress)), Some(features)) if run.features_known => Some(ExplainedMode {
                agent: &run.agent_name,
                words: Some(&features.said),
                progress,
            }),
            (Some((run, _)), _) => Some(ExplainedMode {
                agent: &run.agent_name,
                words: None,
                progress: Progress::Waiting,
            }),
            (None, features) => features.map(|features| ExplainedMode {
                agent: &features.said.explained.agent,
                words: Some(&features.said),
                progress: match (lights_active, self.lights.as_deref(), out_of_date) {
                    (true, Some(lights), _) => Progress::Lights(&lights.view),
                    (_, _, Some(out)) if active_run.is_none() => Progress::OutOfDate(out),
                    _ => Progress::Shown,
                },
            }),
        };
        PartsMode {
            can_follow: picture.first_way().is_some(),
            foreign: picture.foreign,
            from_folder: picture.from_folder.as_deref(),
            fresh_asked: self.fresh_asked,
            selected: self.selected,
            following,
            walk_changed: self.walk_changed.filter(|_| following.is_some()),
            fit_width: self
                .reframe
                .filter(|_| !reduce_motion)
                .map(|(from, share)| glide_width(from, width, share)),
            bare: false,
            next_request: self.next_request,
            prev_request: self.prev_request,
            found: self.found.as_deref(),
            now_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as i64),
            explained,
            run: self.run.as_ref().and_then(RunNow::row),
            walk: features
                .filter(|_| active_run.is_none() && out_of_date.is_none())
                .and_then(|features| {
                    Some(
                        features.said.explained.features[features.lead()?]
                            .name
                            .as_str(),
                    )
                }),
            exact_back: self.by_feature == Some(false),
            offer_back: self.offer_back,
            walk_view: self
                .walk_view
                .map(|(at, stop, share)| match reduce_motion {
                    true if self.follow.is_some() => (at, stop, 1.0),
                    true => (at, stop, 0.0),
                    false => (at, stop, share),
                })
                .filter(|(_, _, share)| *share > 0.0)
                .and_then(|(at, stop, share)| Some((way_of(at)?, stop, share))),
            edit: features
                .filter(|_| out_of_date.is_none())
                .zip(self.edit.as_ref())
                .and_then(|(features, edit)| {
                    let explained = &features.said.explained;
                    // While a block is carried, the feature it hovers over
                    // is the one lit, and the block stands on its ground.
                    let key = edit.carry.as_deref().or(edit.selected.as_deref())?;
                    let block = edit.block.as_deref().and_then(|id| {
                        crate::canvas::parts_edit::block_of(
                            &features.scene,
                            &features.said,
                            key,
                            id,
                        )
                    });
                    Some(crate::canvas::parts_frame::EditView {
                        ground: crate::canvas::parts_edit::ground_of(
                            &features.scene,
                            explained,
                            key,
                        )?,
                        typing: edit.typing.as_deref(),
                        refused: edit.refused.as_deref(),
                        block,
                        lift: block.map_or(0.0, |_| {
                            lift_share(edit.carrying(), self.lift_times, reduce_motion)
                        }),
                        carrying: edit.carrying(),
                    })
                }),
            carry_at_origin: features.is_some()
                && self
                    .edit
                    .as_ref()
                    .is_some_and(|edit| edit.carrying() && edit.carry == edit.selected),
            hiding: self.hiding.filter(|_| features.is_some()),
            hid: self.hid.as_deref().filter(|_| explained.is_some()),
            held_fit: features.and(self.held.as_deref()).map(|pictures| {
                (
                    pictures,
                    held_share(self.carrying, self.lift_times, reduce_motion),
                )
            }),
            closing: features
                .and(self.closing.as_ref())
                .and_then(|(old, share)| {
                    let old = old.features.as_ref()?;
                    Some((&old.scene, &old.said.explained, *share))
                }),
            commands: picture
                .commands
                .as_ref()
                .filter(|_| features.is_none())
                .map(|commands| &commands.pages[commands.page].said),
            buttons: &self.buttons,
            items: &self.items,
            transition: self.transition.as_ref().filter(|_| !reduce_motion).map(
                |(old_pic, old_by_feature, share)| {
                    let (old_scene, old_words) = match old_pic.features.as_ref() {
                        Some(old_features) if *old_by_feature => {
                            (&old_features.scene, &old_features.words)
                        }
                        _ => (&old_pic.scene, &old_pic.words),
                    };
                    (old_scene, old_words, *share)
                },
            ),
            walkless_grounds: &self.walkless_grounds,
            hover_feature: self.hover_feature,
            hover_morph: self.hover_morph,
            pointed_inert: self.pointed_inert,
            glass: self.glass,
            file_key: self.file_key,
            tray: crate::canvas::parts_tray::TrayMode {
                since_begin: self.tray.0,
                leaving: self
                    .tray
                    .1
                    .and_then(|(at, stop, since)| Some((way_of(at)?, stop, since))),
                block: self
                    .block_code
                    .as_ref()
                    .map(|(code, scroll, since, closing)| {
                        (code.as_ref(), *scroll, *since, *closing)
                    }),
                sequence: if self.in_sequence { &picture.ways } else { &[] },
                scroll: self.follow_scroll,
                hide_walk_tray: self.hide_walk_tray,
            },
            has_lit: self
                .lights
                .as_deref()
                .is_some_and(|cache| !cache.lights.lit_features.is_empty()),
            lights_since: self.lights_since.filter(|_| lights_active),
            walk_explain: following
                .as_ref()
                .filter(|f| matches!(f.way.source, WaySource::Feature(_)) && f.at_last())
                .and_then(|_| {
                    self.walk_explain.as_ref().map(|we| WalkExplainView {
                        typing: &we.typing,
                        refused: we.refused.as_deref(),
                    })
                }),
            screens: &picture.screens,
            pending_screen: self
                .pending_screen
                .as_ref()
                .and_then(|pending| pending.as_view()),
            candidate_picker: self
                .candidate_picker
                .as_ref()
                .map(|picker| picker.as_view()),
            screen_warning: self.screen_warning.as_deref(),
            stopped_missing: if picture.foreign {
                0
            } else {
                self.stopped_missing
            },
            can_continue: !picture.foreign && self.can_continue,
            just_saved: !picture.foreign && self.just_saved,
            general: picture.general,
            tab_focus: self.tab_focus.as_deref(),
            walk_warning_expanded: self.walk_warning_expanded,
            note_sides: self.note_sides,
            orbiting: self.orbiting,
            screen_anchors: &self.screen_anchors,
        }
    }

    /// The scene and words that show: the picture by feature's while it
    /// shows, else the exact picture's.
    pub fn scene<'a>(&self, picture: &'a PartsPicture) -> (&'a PartsScene, &'a PartsWords) {
        match picture.features.as_ref() {
            Some(features) if self.by_feature == Some(true) => (&features.scene, &features.words),
            _ => (&picture.scene, &picture.words),
        }
    }

    /// The file path and line range to show in the bottom code tray when
    /// `block` is clicked on the currently displayed scene.
    ///
    /// On a command-line tool's picture, each command block resolves to that
    /// command's own match arm or handler lines rather than the whole
    /// enclosing dispatcher function or file.
    pub fn block_code_span(
        &self,
        picture: &PartsPicture,
        index: &GraphIndex,
        block: BlockRef,
    ) -> Option<(String, Option<u32>, Option<u32>)> {
        let showing_features = picture.features.is_some() && self.by_feature == Some(true);
        if !showing_features && block.ground == 0 && block.block == 0 {
            if let Some(span) = picture
                .commands
                .as_ref()
                .and_then(|commands| commands.pages.get(commands.page))
                .and_then(|page| page.code_spans.get(block.slab))
                .and_then(|span| span.as_ref())
            {
                return Some((span.path.clone(), Some(span.start_line), span.end_line));
            }
        }
        let (scene, _) = self.scene(picture);
        let at = scene
            .grounds
            .get(block.ground)?
            .slabs
            .get(block.slab)?
            .blocks
            .get(block.block)?;
        let node = index.nodes().get(at.node)?;
        let path = node.path.clone()?;
        Some((path, node.start_line, node.end_line))
    }

    /// Reads the code of `block` on the currently displayed scene for the
    /// bottom code tray.
    pub fn block_code(
        &self,
        picture: &PartsPicture,
        index: &GraphIndex,
        root: &Path,
        block: BlockRef,
    ) -> Option<crate::canvas::parts_tray::BlockCode> {
        let (path, start_line, end_line) = self.block_code_span(picture, index, block)?;
        let text = std::fs::read_to_string(root.join(&path)).ok()?;
        Some(crate::canvas::parts_tray::BlockCode::of(
            block, &path, &text, start_line, end_line,
        ))
    }
}

/// A request, feature, or file lesson being followed.
#[derive(Debug, Clone, Copy)]
pub struct FollowState {
    pub way: WayAt,
    pub stop: usize,
    /// How far the stop's code is scrolled in rows (for long lesson parts).
    pub scroll: usize,
    /// When the reader came to `stop`.
    pub(crate) step_at: Instant,
    pub(crate) came_from: Option<usize>,
    /// The camera before following began, to go back to.
    camera_before: StackCamera,
    /// When following began.
    pub(crate) began: Instant,
    /// The sentence that says the way changed with a saved file, until
    /// the next step (or for the rest of a lesson walk).
    pub(crate) changed: Option<&'static str>,
    /// True when the active stop's warning/note pill is expanded.
    pub(crate) warning_expanded: bool,
}

/// A file's lesson being walked (`WayAt::Lesson`), together with the code
/// tray snapshot to restore on Done or the first Esc.
#[derive(Debug, Clone)]
pub struct LessonWalk {
    pub way: Rc<Way>,
    pub lesson: und_core::enrich::Lesson,
    pub return_code: Option<(Rc<crate::canvas::parts_tray::BlockCode>, usize)>,
    pub return_selected: Option<Target>,
}

/// Lookup state for a stored lesson on the currently open block's file.
#[derive(Debug, Clone)]
pub enum FileLesson {
    Loading {
        seq: u64,
        path: String,
    },
    Ready {
        path: String,
        lesson: Option<und_core::enrich::Lesson>,
    },
}

/// What the picture says when a saved file changed the followed request, or
/// changed the file of a lesson being walked.
pub const WALK_CHANGED_FROM_HERE: &str =
    "the code of this request changed, so the walk starts again from this stop.";
pub const WALK_CHANGED_FROM_START: &str =
    "the code of this request changed, so the walk starts again from the start.";
pub const LESSON_CHANGED: &str =
    "this file changed after its walk-through was written, so its lines are shown as they were.";

/// Where a followed request stands on the picture read again: its way,
/// the stop, and whether its stops changed. Its own stop when they are as
/// they were, else the same function when it is still on the way, else
/// the first stop. `None` when the request is gone, and for a feature's
/// walk, which ends as before.
fn walk_again(
    before: &PartsPicture,
    after: &PartsPicture,
    at: WayAt,
    stop: usize,
) -> Option<(WayAt, usize, bool)> {
    let WayAt::Request(_) = at else {
        return None;
    };
    let way = before.way(at)?;
    let place = |stop: &WayStop| (stop.path.clone(), stop.name.clone());
    let places = |way: &Way| way.stops.iter().map(place).collect::<Vec<_>>();
    let was = places(way);
    let kind = std::mem::discriminant(&way.source);
    let same_request =
        |new: &Way| std::mem::discriminant(&new.source) == kind && new.title == way.title;
    let found = after
        .ways
        .iter()
        .enumerate()
        .filter_map(|(bridge, new)| Some((bridge, new.as_ref().filter(|new| same_request(new))?)))
        .collect::<Vec<_>>();
    // The same stops first, when the request is sent from two places.
    let (bridge, new) = found
        .iter()
        .find(|(_, new)| places(new) == was)
        .or(found.first())?;
    if places(new) == was {
        return Some((WayAt::Request(*bridge), stop, false));
    }
    let here = way.stops.get(stop).map(place);
    let now = here
        .and_then(|here| new.stops.iter().position(|stop| place(stop) == here))
        .unwrap_or(0);
    Some((WayAt::Request(*bridge), now, true))
}

/// The block or bridge chosen on `before`, on `after`: the block with the
/// same name in the same file, or the bridge of the same request. `None`
/// when it is gone.
fn chosen_again(
    before: &PartsPicture,
    after: &PartsPicture,
    by_feature: bool,
    chosen: Target,
) -> Option<Target> {
    let shown = |picture: &PartsPicture| -> (PartsScene, PartsWords) {
        match picture.features.as_ref() {
            Some(features) if by_feature => (features.scene.clone(), features.words.clone()),
            _ => (picture.scene.clone(), picture.words.clone()),
        }
    };
    let (_, old_words) = shown(before);
    let (scene, words) = shown(after);
    match chosen {
        Target::Block(at) => {
            let file = old_words.file_ids.get(at.ground)?.get(at.slab)?;
            let name = old_words
                .blocks
                .get(at.ground)?
                .get(at.slab)?
                .get(at.block)?;
            words
                .file_ids
                .iter()
                .enumerate()
                .flat_map(|(ground, files)| {
                    files
                        .iter()
                        .enumerate()
                        .map(move |(slab, id)| (ground, slab, id))
                })
                .filter(|(_, _, id)| *id == file)
                .find_map(|(ground, slab, _)| {
                    let block = words
                        .blocks
                        .get(ground)?
                        .get(slab)?
                        .iter()
                        .position(|b| b == name)?;
                    scene
                        .grounds
                        .get(ground)?
                        .slabs
                        .get(slab)?
                        .blocks
                        .get(block)
                        .map(|_| {
                            Target::Block(BlockRef {
                                ground,
                                slab,
                                block,
                            })
                        })
                })
        }
        Target::Bridge(bridge) => {
            let tag = old_words.tags.get(bridge)?;
            let now = words.tags.iter().position(|t| t == tag)?;
            (now < scene.bridges.len()).then_some(Target::Bridge(now))
        }
        Target::Screen(id) => after
            .screens
            .iter()
            .any(|s| s.id == id)
            .then_some(Target::Screen(id)),
        _ => None,
    }
}

/// Remaps a lesson walk's stop placements (`StopOn`) from `before` onto
/// `after` so no `BlockRef` or `SlabRef` goes out of bounds after a rescan.
fn remap_lesson_way(
    before: &PartsPicture,
    after: &PartsPicture,
    by_feature: bool,
    way: &Way,
) -> Way {
    let (after_scene, after_words) = match after.features.as_ref() {
        Some(features) if by_feature => (&features.scene, &features.words),
        _ => (&after.scene, &after.words),
    };
    let slab_for_path = |path: &str| -> StopOn {
        for (g, files) in after_words.file_ids.iter().enumerate() {
            for (s, id) in files.iter().enumerate() {
                if id == path {
                    let slab = &after_scene.grounds[g].slabs[s];
                    if let Some(b) = slab.blocks.iter().position(|block| block.node == slab.file) {
                        return StopOn::Block(BlockRef {
                            ground: g,
                            slab: s,
                            block: b,
                        });
                    }
                    return StopOn::Slab(SlabRef { ground: g, slab: s });
                }
            }
        }
        StopOn::Nowhere
    };
    let mut next = way.clone();
    for stop in &mut next.stops {
        stop.on = match stop.on {
            StopOn::Block(at) => match chosen_again(before, after, by_feature, Target::Block(at)) {
                Some(Target::Block(new_at)) => StopOn::Block(new_at),
                _ => slab_for_path(&stop.path),
            },
            StopOn::Slab(_) => slab_for_path(&stop.path),
            StopOn::Nowhere => StopOn::Nowhere,
        };
    }
    next
}

/// True when `code.at` still points to a block of `code.path` in `picture`.
fn block_still_there(
    picture: Option<&(PathBuf, Rc<PartsPicture>)>,
    by_feature: Option<bool>,
    code: &crate::canvas::parts_tray::BlockCode,
) -> bool {
    picture.is_some_and(|(_, picture)| {
        let (scene, words) = match picture.features.as_ref() {
            Some(features) if by_feature == Some(true) => (&features.scene, &features.words),
            _ => (&picture.scene, &picture.words),
        };
        words
            .file_ids
            .get(code.at.ground)
            .and_then(|slabs| slabs.get(code.at.slab))
            .is_some_and(|path| *path == code.path)
            && scene
                .grounds
                .get(code.at.ground)
                .and_then(|g| g.slabs.get(code.at.slab))
                .and_then(|s| s.blocks.get(code.at.block))
                .is_some()
    })
}

/// A note's text following its dot.
#[derive(Clone, Copy, Debug)]
struct Follow {
    x: Spring,
    y: Spring,
}

/// How the light on the glass and its parallax trail the pointer.
#[derive(Default)]
struct GlassSmooth {
    at: Pt,
    presence: f32,
    parallax: Pt,
    last: Option<Ms>,
}

/// The two buttons of a hovered feature growing out of one drop of glass,
/// and merging back into it when the pointer leaves.
#[derive(Default)]
struct MorphState {
    /// The feature whose buttons they are while they show.
    feature: Option<usize>,
    /// Whether they grow (the pointer is on the name) or shrink back.
    entering: bool,
    /// When that began, in `PartsState::now_ms`, and how far they had
    /// grown then.
    since: Ms,
    from: f32,
}

/// Smooth look/view transition state (`exact <-> by-feature`,
/// `strips <-> islands <-> building`).
#[derive(Clone)]
struct ViewTransition {
    old_picture: Rc<PartsPicture>,
    old_by_feature: bool,
    began: Instant,
}

#[derive(Default)]
pub struct PartsMemo {
    pub view: Option<FrameView>,
    pub hits: Vec<Hit>,
    pub notes: Vec<NoteOut>,
    /// Where in the window the picture was painted.
    pub origin: Option<Pt>,
    follow: [Option<Follow>; 3],
    screen_follow: Vec<(i64, Follow)>,
    pub(crate) note_sides: [Option<bool>; 3],
    last_paint: Option<Instant>,
    /// The notes still move toward their dots.
    pub following: bool,
    /// The size of the picture in the last frame.
    pub room: Option<(f32, f32)>,
    /// The actions of the last frame that could not be done: their
    /// buttons were dim.
    pub cannot: Vec<ActionKey>,
    /// The corridor of the feature hovered in the last frame (`Frame::hover_hull`).
    pub hover_hull: Option<(usize, Bounds<f32>)>,
    /// The tray of code at rest, as the last frame drew it.
    pub tray: Option<Bounds<f32>>,
    /// The code well inside the tray at rest, for scrollbar dragging.
    pub tray_well: Option<Bounds<f32>>,
    /// What the last frame lit as pointed at.
    pub pointed: Option<Target>,
    /// Cached `DrawOp`s from the last settled `build_frame` + `ways_lines` pass.
    pub(crate) cached_frame: Option<(CachedFrameKey, Vec<crate::canvas::parts_frame::DrawOp>)>,
}

impl PartsMemo {
    /// Where each note's line ends in the next frame, on its way.
    pub fn follow(&self) -> [Option<Pt>; 3] {
        self.follow
            .map(|follow| follow.map(|f| point(f.x.value, f.y.value)))
    }

    /// Spring-damped resting origins for expanded 3D visual cards.
    pub fn screen_anchors(&self) -> Vec<(i64, Pt)> {
        self.screen_follow
            .iter()
            .map(|&(id, f)| (id, point(f.x.value, f.y.value)))
            .collect()
    }

    /// Takes in the new frame along with expanded 3D visual card goals,
    /// spring-damping card transitions after drag release (or snapping 1:1
    /// during active drag / Motion: Less).
    #[allow(clippy::too_many_arguments)]
    pub fn take_with_screens(
        &mut self,
        view: Option<FrameView>,
        hits: Vec<Hit>,
        notes: Vec<NoteOut>,
        screen_goals: &[(i64, Pt)],
        snap_screens: bool,
        origin: Pt,
        reduce_motion: bool,
        room: (f32, f32),
    ) {
        let now = crate::clock::now();
        let dt = self
            .last_paint
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
        self.last_paint = Some(now);
        self.take_dt_with_screens(
            view,
            hits,
            notes,
            screen_goals,
            snap_screens,
            origin,
            reduce_motion,
            room,
            dt,
        );
    }

    /// `take` with a given time since the last frame: the clip test steps
    /// the springs at a fixed rate.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn take_dt(
        &mut self,
        view: Option<FrameView>,
        hits: Vec<Hit>,
        notes: Vec<NoteOut>,
        origin: Pt,
        reduce_motion: bool,
        room: (f32, f32),
        dt: f32,
    ) {
        self.take_dt_with_screens(
            view,
            hits,
            notes,
            &[],
            false,
            origin,
            reduce_motion,
            room,
            dt,
        );
    }

    /// Unified spring-stepping entry point for both note callout leaders and
    /// expanded 3D visual card anchors.
    #[allow(clippy::too_many_arguments)]
    pub fn take_dt_with_screens(
        &mut self,
        view: Option<FrameView>,
        hits: Vec<Hit>,
        notes: Vec<NoteOut>,
        screen_goals: &[(i64, Pt)],
        snap_screens: bool,
        origin: Pt,
        reduce_motion: bool,
        room: (f32, f32),
        dt: f32,
    ) {
        self.room = Some(room);
        let mut following = false;
        let mut follow = [None; 3];
        let mut note_sides = [None; 3];
        for note in &notes {
            let slot = note.kind.index();
            let goal = note.goal;
            let mut spring = self.follow[slot].unwrap_or(Follow {
                x: Spring::new(goal.x),
                y: Spring::new(goal.y),
            });
            spring.x.step(goal.x, dt, SPRING_NOTE_FOLLOW, reduce_motion);
            spring.y.step(goal.y, dt, SPRING_NOTE_FOLLOW, reduce_motion);
            following |= !spring.x.is_settled(goal.x, 0.05) || !spring.y.is_settled(goal.y, 0.05);
            follow[slot] = Some(spring);
            note_sides[slot] = Some(note.on_left);
        }
        let mut next_screens: Vec<(i64, Follow)> = Vec::with_capacity(screen_goals.len());
        for &(id, goal) in screen_goals {
            let mut spring = self
                .screen_follow
                .iter()
                .find(|&&(prev_id, _)| prev_id == id)
                .map(|&(_, f)| f)
                .unwrap_or(Follow {
                    x: Spring::new(goal.x),
                    y: Spring::new(goal.y),
                });
            if reduce_motion || snap_screens {
                spring.x = Spring::new(goal.x);
                spring.y = Spring::new(goal.y);
            } else {
                spring.x.step(goal.x, dt, SPRING_NOTE_FOLLOW, false);
                spring.y.step(goal.y, dt, SPRING_NOTE_FOLLOW, false);
                let settled =
                    spring.x.is_settled(goal.x, 0.25) && spring.y.is_settled(goal.y, 0.25);
                if settled {
                    spring.x = Spring::new(goal.x);
                    spring.y = Spring::new(goal.y);
                } else {
                    following = true;
                }
            }
            next_screens.push((id, spring));
        }
        self.follow = follow;
        self.note_sides = note_sides;
        self.screen_follow = next_screens;
        self.following = following;
        self.view = view;
        self.hits = hits;
        self.notes = notes;
        self.origin = Some(origin);
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// What a release of the mouse button was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartsClick {
    Drag,
    Target(Option<Target>),
}

/// The stale paths and gone feature markers represented by `out`, kept in
/// `PartsState::dismissed_stale` when the person presses `Esc` "Later".
fn stale_markers(out: &OutOfDate) -> BTreeSet<String> {
    out.features
        .iter()
        .flat_map(|(_, paths)| paths.iter().cloned())
        .chain(out.gone.iter().map(|key| format!("gone:{key}")))
        .collect()
}

/// The state of the picture between frames.
pub struct PartsState {
    picture: Option<(PathBuf, Rc<PartsPicture>)>,
    /// Non-Map tab focus overlay (Story, Quiz, Changes, Catch-Up).
    pub tab_focus: Option<Rc<TabFocus>>,
    /// Key identifying the last tab/step focus so camera glides once per step
    /// change without fighting user pan/orbit/zoom.
    focus_key: Option<u64>,
    /// When the picture first appeared for the open project.
    shown_since: Cell<Option<Instant>>,
    /// The picture in the look it had before the open project's picture
    /// by feature came in another one: it fades while the new one builds
    /// (`parts_looks::fading`).
    old_look: Option<Rc<PartsPicture>>,
    /// Smooth matching-node transition across look/view switches
    /// (`exact <-> by-feature`, `strips <-> islands <-> building`).
    view_transition: Option<ViewTransition>,
    /// Where the camera is going; `camera_now` is where it is.
    pub camera: StackCamera,
    glide: Option<(StackCamera, Instant)>,
    drag: Option<(Point<Pixels>, Point<Pixels>, bool)>,
    /// What the mouse button went down on. A click does what it was
    /// pressed on, also when the picture moved before it was let go (a
    /// panel sliding in or a glide).
    pressed_on: Option<Target>,
    /// The pointer over the picture, in window coordinates.
    pub pointer: Option<Point<Pixels>>,
    /// What the pointer was on at the last move.
    pub pointed: Option<Target>,
    /// The feature the pointer last pointed at by its name; kept while it
    /// moves onto the buttons beside the name.
    pub hover_feature: Option<usize>,
    /// A key that went down, and when.
    pub press: Option<(ActionKey, Instant)>,
    /// What the pointer does to the buttons: on, down, up, and the ones
    /// that could not do their action.
    buttons: ButtonTracker<ActionKey>,
    /// What the pointer does to non-button canvas items (blocks, bridges,
    /// feature names, words, screenshots): shared hover/press/cannot feel.
    items: ItemTracker<Target>,
    /// Where the tracker's clock starts.
    clock: Instant,
    /// A test holds the clock still and moves it by hand (`freeze_clock`).
    frozen_ms: Cell<Option<Ms>>,
    /// The light and the parallax as they trail the pointer.
    glass_state: RefCell<GlassSmooth>,
    /// How far the buttons of the hovered feature have grown from their
    /// drop.
    morph_state: RefCell<MorphState>,
    /// `true` while either still moves, after the last frame.
    glass_moves: Cell<bool>,
    /// Last pointer position that triggered a glass-parallax redraw, used to
    /// skip sub-threshold 1px micro-movements over empty canvas.
    last_glass_pointer: Option<Point<Pixels>>,
    /// One-shot background timer waking the picture at the end of a bridge-light
    /// pause or on the next blinking caret edge.
    wake_timer: WakeTimer,
    /// Last observed `window.is_window_active()` value so reactivation refreshes
    /// cached OS settings and deactivation cancels stale presses/timers.
    was_window_active: Cell<bool>,
    /// Since when the pointer has been outside the corridor of the
    /// hovered feature (`hover_active`).
    hover_out: Cell<Option<Ms>>,
    pub memo: Rc<RefCell<PartsMemo>>,
    pub painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Hears when the window becomes active or not, for the idle motion.
    activation: Option<Subscription>,
    /// The request, feature, or file lesson being followed.
    pub follow: Option<FollowState>,
    /// The file lesson currently being walked (`WayAt::Lesson`), with its
    /// in-memory text and the block code snapshot to return to.
    pub lesson: Option<LessonWalk>,
    /// The change walk currently being walked (`WayAt::Change`).
    pub change: Option<Rc<Way>>,
    /// Lookup state for a stored lesson on the currently open block's file.
    pub file_lesson: Option<FileLesson>,
    /// Monotonic token to reject stale background lesson lookups.
    lesson_lookup_seq: u64,
    /// The feature walk that ended, and when its view began to glide
    /// back to the whole picture.
    walk_left: Option<(WayAt, usize, Instant)>,
    /// The way and stop that ended, and when: its code tray flows back
    /// (`parts_tray::drop_out`).
    tray_left: Option<(WayAt, usize, Instant)>,
    /// A clicked block's code in the tray (`parts_tray::BlockCode`), its
    /// scroll in rows, and when it opened; or, closing, when it began to.
    block_code: Option<(
        Rc<crate::canvas::parts_tray::BlockCode>,
        usize,
        Instant,
        bool,
    )>,
    /// The scroll bar of the block's code in the tray is held: how far
    /// below the top of the thumb the hand holds it.
    tray_grab: Option<f32>,
    /// The block or bridge chosen with the keyboard.
    pub selected: Option<Target>,
    /// The requests are followed one after the other (way 1 of the first
    /// screen): the last stop of one leads to the next.
    tour: bool,
    /// The places that match typed words (way 3 of the first screen).
    pub found: Option<Rc<FoundState>>,
    /// The picture's width before the reading panel came or went, and
    /// when: the picture glides to its new width.
    reframe: Option<(f32, Instant)>,
    /// `Some(true)` while the picture by feature shows (way 1 of the
    /// first screen, for a project an agent explained), `Some(false)`
    /// while `E` shows the exact picture in its place.
    pub by_feature: Option<bool>,
    /// The person's agent explaining the project: offered, at work or
    /// failed. Dropping it stops the run, so opening another project
    /// stops it.
    pub explain: Option<ExplainRun>,
    /// The person's agent explaining one open file's lesson: offered, at
    /// work or failed. Kept separate from `explain` so the picture is not
    /// dimmed while a file is explained. Dropping it stops the run.
    pub lesson_run: Option<ExplainRun>,
    /// The person's agent can be offered (an agent is chosen and found).
    /// Set by the window from the settings; with no features stored, the
    /// exact picture then offers "What it does" again after "not now" or a
    /// stop (issue #427).
    pub can_offer: bool,
    /// The feature selected on the picture by feature, and its typed name.
    pub edit: crate::canvas::parts_edit::FeatureEdit,
    /// A feature being hidden: its ground, and when it began to sink.
    hiding: Option<(usize, Instant)>,
    /// The feature the person hid last, by key and name, until it shows
    /// again: `U` or its button shows it again.
    pub hid: Option<(String, String)>,
    /// After a feature was hidden: the picture before, and when the
    /// others began to close up.
    closing: Option<(Rc<PartsPicture>, Instant)>,
    /// While a block is carried: the picture before it was lifted. The
    /// picture that shows is the one with the block where it hovers.
    carry_base: Option<Rc<PartsPicture>>,
    /// When the carried block was lifted.
    lifted: Option<Instant>,
    /// When a block was put down.
    landed: Option<Instant>,
    /// While a block is carried and until it has landed: the picture for
    /// each feature it can hover over, by feature key (the one it came
    /// from with the picture before it was lifted).
    carry_pictures: Vec<(String, Rc<PartsPicture>)>,
    /// "Start fresh" was pressed once on a map someone else made: the row
    /// asks for a yes before the map is moved aside.
    pub fresh_asked: bool,
    /// What changed in the code since the agent explained the project
    /// (board B6). Computed from `Explained` on load, reload, edit and
    /// after a run; never shown during a run or on the exact picture.
    pub out_of_date: Option<OutOfDate>,
    /// The set of stale paths (and gone markers) the person dismissed with
    /// `Esc` "Later", kept for this session until another file changes.
    pub dismissed_stale: Option<BTreeSet<String>>,
    /// Keys of gone features already handled by an update run
    /// (`JobEvent::Gone`), so B6 does not reappear for them while they
    /// stay absent from the map.
    acknowledged_gone: BTreeSet<String>,
    /// `true` right after entering the picture by feature, until checked
    /// for auto-update under `SpendRule::GoAhead`.
    entered_by_feature: bool,
    /// Board C2 ("lights on") is toggled on for the open project.
    pub lights_on: bool,
    /// When the person entered "lights on", for the block-by-block reveal.
    lights_since: Option<Instant>,
    /// Cached lights data for the open project's features.
    pub lights: Option<Rc<LightsCache>>,
    /// The person's own words typed at the last stop of a feature's walk.
    pub walk_explain: WalkExplain,
    /// Point-at-code state while adding a screenshot (#285).
    pub pending_screen: Option<crate::canvas::screens::PendingScreen>,
    /// Project screenshot candidate picker (#286).
    pub candidate_picker: Option<crate::canvas::screens::CandidatePicker>,
    /// Plain sentence shown in warning color next to the row when a screenshot
    /// was refused (#275, #285).
    pub screen_warning: Option<String>,
    /// `true` right after a project explain, continue, or update run finishes
    /// cleanly with no missing ways; cleared on open, reload, walk, switch,
    /// edit, or starting another run (issue #598).
    pub just_saved: bool,
    /// Bumped each time `open` loads a project, so delayed timers from an
    /// earlier project or session cancel cleanly.
    /// When `true`, hides the bottom canvas code tray during a staged feature
    /// walk so conceptual stages appear first and `"Show code"` reveals the
    /// single full wrapped code tray on demand.
    pub hide_walk_tray: bool,
    generation: u64,
}

impl Default for PartsState {
    fn default() -> Self {
        Self::new()
    }
}

impl PartsState {
    pub fn new() -> Self {
        Self {
            picture: None,
            tab_focus: None,
            focus_key: None,
            shown_since: Cell::new(None),
            old_look: None,
            view_transition: None,
            camera: FIRST_CAMERA,
            glide: None,
            drag: None,
            pressed_on: None,
            pointer: None,
            pointed: None,
            hover_feature: None,
            press: None,
            buttons: ButtonTracker::new(),
            items: ItemTracker::new(),
            clock: crate::clock::now(),
            frozen_ms: Cell::new(None),
            glass_state: RefCell::new(GlassSmooth::default()),
            morph_state: RefCell::new(MorphState::default()),
            glass_moves: Cell::new(false),
            last_glass_pointer: None,
            wake_timer: WakeTimer::new(),
            was_window_active: Cell::new(false),
            hover_out: Cell::new(None),
            memo: Rc::new(RefCell::new(PartsMemo::default())),
            painted_at: Rc::new(Cell::new(None)),
            activation: None,
            follow: None,
            lesson: None,
            change: None,
            file_lesson: None,
            lesson_lookup_seq: 0,
            walk_left: None,
            tray_left: None,
            block_code: None,
            tray_grab: None,
            selected: None,
            tour: false,
            found: None,
            reframe: None,
            by_feature: None,
            explain: None,
            lesson_run: None,
            can_offer: false,
            edit: Default::default(),
            hiding: None,
            hid: None,
            closing: None,
            carry_base: None,
            lifted: None,
            landed: None,
            carry_pictures: Vec::new(),
            fresh_asked: false,
            out_of_date: None,
            dismissed_stale: None,
            acknowledged_gone: BTreeSet::new(),
            entered_by_feature: false,
            lights_on: false,
            lights_since: None,
            lights: None,
            walk_explain: WalkExplain::default(),
            pending_screen: None,
            candidate_picker: None,
            screen_warning: None,
            just_saved: false,
            hide_walk_tray: false,
            generation: 0,
        }
    }

    /// Monotonic counter bumped on every `open` call, used to guard delayed
    /// timers against firing in a different project or session.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// `true` while a feature hide sink animation is in progress.
    pub fn is_hiding(&self) -> bool {
        self.hiding.is_some()
    }

    /// Keeps the subscription that redraws when the window becomes active
    /// or not, for as long as the picture lives.
    pub fn keep(&mut self, activation: Subscription) {
        self.activation = Some(activation);
    }

    /// A project was opened: its picture, or `None` when it keeps the
    /// building. The picture builds again the next time it shows.
    pub fn open(&mut self, root: &Path, picture: Option<PartsPicture>) {
        self.generation = self.generation.wrapping_add(1);
        self.picture = picture.map(|picture| (root.to_path_buf(), Rc::new(picture)));
        self.shown_since.set(None);
        self.old_look = None;
        self.view_transition = None;
        self.camera = FIRST_CAMERA;
        self.glide = None;
        self.drag = None;
        self.pressed_on = None;
        self.pointer = None;
        self.pointed = None;
        self.hover_feature = None;
        self.hover_out.set(None);
        *self.morph_state.borrow_mut() = MorphState::default();
        self.glass_moves.set(false);
        self.last_glass_pointer = None;
        self.wake_timer.clear();
        self.press = None;
        self.buttons = ButtonTracker::new();
        self.items = ItemTracker::new();
        self.follow = None;
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.tour = false;
        self.found = None;
        self.selected = None;
        // The code in the tray was the project before's.
        self.walk_left = None;
        self.tray_left = None;
        self.block_code = None;
        self.tray_grab = None;
        self.reframe = None;
        self.by_feature = self.by_feature_only().then_some(true);
        self.explain = None;
        self.lesson_run = None;
        self.edit = Default::default();
        self.hiding = None;
        self.hid = None;
        self.closing = None;
        self.carry_base = None;
        self.lifted = None;
        self.landed = None;
        self.carry_pictures.clear();
        self.fresh_asked = false;
        self.pending_screen = None;
        self.candidate_picker = None;
        self.screen_warning = None;
        self.just_saved = false;
        self.tab_focus = None;
        self.focus_key = None;
        self.dismissed_stale = None;
        self.acknowledged_gone.clear();
        self.entered_by_feature = self.by_feature == Some(true);
        self.lights_on = false;
        self.lights_since = None;
        self.lights = None;
        self.walk_explain = WalkExplain::default();
        let out = self.picture_out_of_date();
        self.apply_out_of_date(out, false);
        self.memo.borrow_mut().reset();
    }

    /// The open project was read again: the new picture shows at once,
    /// seen from where the camera is.
    pub fn read_again(&mut self, root: &Path, picture: Option<PartsPicture>) {
        self.just_saved = false;
        let had = self.picture.is_some();
        if !had {
            self.shown_since.set(None);
        }
        // The picture by feature came in another look: it builds again,
        // its grounds settling and its blocks rising.
        let look = |picture: &Option<(PathBuf, Rc<PartsPicture>)>| {
            picture
                .as_ref()
                .and_then(|(_, p)| p.features.as_ref())
                .map(|features| features.look)
        };
        let old_look = look(&self.picture);
        let old = self.picture.take();
        if old.as_ref().is_none_or(|(built_for, _)| built_for != root) {
            self.hid = None;
            self.dismissed_stale = None;
            self.acknowledged_gone.clear();
            self.lights_on = false;
            self.lights_since = None;
            self.lights = None;
        }
        self.picture = picture.map(|picture| (root.to_path_buf(), Rc::new(picture)));
        // A saved file often leaves the followed request and the chosen
        // block as they were: they stay. A request whose stops changed
        // starts again from the stop still there, and says so.
        let before = old
            .as_ref()
            .filter(|(built_for, _)| built_for == root)
            .map(|(_, picture)| picture.clone());
        let after = self.picture.as_ref().map(|(_, picture)| picture.clone());
        let mut lesson_changed = false;
        let (kept, selected) = match (before, after) {
            (Some(before), Some(after)) => (
                self.follow.and_then(|follow| {
                    if follow.way == WayAt::Lesson {
                        let walk = self.lesson.as_mut()?;
                        let disk_matches = std::fs::read_to_string(root.join(&walk.lesson.path))
                            .ok()
                            .as_deref()
                            == Some(walk.lesson.text.as_str());
                        walk.way = Rc::new(remap_lesson_way(
                            &before,
                            &after,
                            self.by_feature == Some(true),
                            &walk.way,
                        ));
                        if !disk_matches {
                            lesson_changed = true;
                        }
                        return Some(FollowState {
                            came_from: None,
                            changed: if !disk_matches {
                                Some(LESSON_CHANGED)
                            } else {
                                follow.changed
                            },
                            ..follow
                        });
                    }
                    let (way, stop, changed) =
                        walk_again(&before, &after, follow.way, follow.stop)?;
                    Some(FollowState {
                        way,
                        stop,
                        step_at: if changed {
                            crate::clock::now()
                        } else {
                            follow.step_at
                        },
                        came_from: follow.came_from.filter(|_| !changed),
                        changed: if changed {
                            Some(if stop == 0 {
                                WALK_CHANGED_FROM_START
                            } else {
                                WALK_CHANGED_FROM_HERE
                            })
                        } else {
                            follow.changed
                        },
                        warning_expanded: follow.warning_expanded
                            && !changed
                            && stop == follow.stop,
                        ..follow
                    })
                }),
                self.selected.and_then(|selected| {
                    chosen_again(&before, &after, self.by_feature == Some(true), selected)
                }),
            ),
            _ => (None, None),
        };
        if old_look.is_some() && look(&self.picture) != old_look {
            self.old_look = None;
            let old_pic = old
                .filter(|(built_for, _)| built_for == root)
                .map(|(_, picture)| picture);
            // Smoothly glide matching items from the previous look when the
            // picture by feature is showing; keep `shown_since` settled so
            // nothing vanishes or rebuilds once `VIEW_TRANSITION_SECS` ends.
            self.view_transition =
                if self.by_feature == Some(true) && !crate::platform::reduce_motion_enabled() {
                    old_pic.map(|old_picture| ViewTransition {
                        old_picture,
                        old_by_feature: true,
                        began: crate::clock::now(),
                    })
                } else {
                    None
                };
        }
        self.items = ItemTracker::new();
        self.pointed = None;
        // A request that is gone ends its walk, and the tour with it.
        self.tour = self.tour && kept.is_some();
        self.follow = kept;
        if self.follow.is_none_or(|follow| follow.way != WayAt::Lesson) {
            self.lesson = None;
        }
        if self.follow.is_none_or(|follow| follow.way != WayAt::Change) {
            self.change = None;
        }
        if lesson_changed {
            self.file_lesson = None;
            self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        }
        self.found = None;
        self.selected = selected;
        let explained = self
            .picture
            .as_ref()
            .is_some_and(|(_, p)| p.features.is_some());
        self.by_feature = if self.by_feature_only() {
            Some(true)
        } else {
            self.by_feature.filter(|_| explained)
        };
        if !explained {
            self.lights_on = false;
            self.lights_since = None;
            self.lights = None;
        }
        if self.follow.is_none() {
            self.walk_explain = WalkExplain::default();
        }
        self.fresh_asked = false;
        self.pending_screen = None;
        self.candidate_picker = None;
        self.screen_warning = None;
        // A block's code stays in the tray only while its place in the
        // picture still holds the same file: the file may be gone, or
        // another block may stand there now.
        let same_place = self.block_code.as_ref().is_none_or(|(code, ..)| {
            block_still_there(self.picture.as_ref(), self.by_feature, code)
        });
        if !same_place {
            self.block_code = None;
            self.file_lesson = None;
            self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
            self.dismiss_idle_lesson_run();
        } else if let Some(FileLesson::Ready {
            path,
            lesson: Some(lesson),
        }) = &self.file_lesson
        {
            if std::fs::read_to_string(root.join(path)).ok().as_deref()
                != Some(lesson.text.as_str())
            {
                self.file_lesson = None;
                self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
            }
        }
        self.keep_edit();
        let out = self.picture_out_of_date();
        self.apply_out_of_date(out, true);
    }

    /// The person renamed or hid a feature: the picture by feature as it
    /// is now shows at once, from where the camera is, with the feature
    /// still selected when it shows. `closes` lets the others come from
    /// their old places.
    pub fn features_changed(&mut self, root: &Path, picture: Option<PartsPicture>, closes: bool) {
        let old = self.picture(root);
        let old_look = old
            .as_ref()
            .and_then(|p| p.features.as_ref())
            .map(|f| f.look);
        self.picture = picture.map(|picture| (root.to_path_buf(), Rc::new(picture)));
        let new_look = self
            .picture
            .as_ref()
            .and_then(|(_, p)| p.features.as_ref())
            .map(|f| f.look);
        self.hiding = None;
        self.closing = old
            .as_ref()
            .filter(|_| closes)
            .map(|old| (old.clone(), crate::clock::now()));
        if !closes && old_look.is_some() && new_look != old_look {
            self.old_look = None;
            self.view_transition =
                if self.by_feature == Some(true) && !crate::platform::reduce_motion_enabled() {
                    old.map(|old_picture| ViewTransition {
                        old_picture,
                        old_by_feature: true,
                        began: crate::clock::now(),
                    })
                } else {
                    None
                };
        } else if closes || crate::platform::reduce_motion_enabled() {
            self.view_transition = None;
        }
        self.items = ItemTracker::new();
        self.pointed = None;
        self.keep_edit();
        let out = self.picture_out_of_date();
        self.apply_out_of_date(out, false);
    }

    /// Drops a selection whose feature no longer shows.
    fn keep_edit(&mut self) {
        let shown = self.shown_features();
        self.edit.keep_to(&shown);
        // A hidden feature that shows again needs no button to show it.
        if self
            .hid
            .as_ref()
            .is_some_and(|(key, _)| shown.iter().any(|s| &s.key == key))
        {
            self.hid = None;
        }
    }

    /// The name feature `key` shows on the picture by feature.
    pub fn shown_name(&self, key: &str) -> Option<String> {
        self.shown_features()
            .into_iter()
            .find(|s| s.key == key)
            .map(|s| s.name)
    }

    /// The features on the picture by feature, in the order of `Tab`.
    /// While a block is carried, as they were before it was lifted.
    fn shown_features(&self) -> Vec<crate::canvas::parts_edit::Shown> {
        let base = self
            .carry_base
            .as_ref()
            .and_then(|base| base.features.as_ref());
        base.or(self.features())
            .map(|features| crate::canvas::parts_edit::shown(&features.scene, &features.said))
            .unwrap_or_default()
    }

    /// A key for the selection and the typed name, while the picture by
    /// feature shows and nothing is followed or found.
    pub fn edit_key(
        &mut self,
        key: crate::canvas::parts_edit::EditKey,
    ) -> crate::canvas::parts_edit::Answer {
        use crate::canvas::parts_edit::Answer;
        if !self.shows_by_feature()
            || self.follow.is_some()
            || self.found.is_some()
            || self.active_out_of_date().is_some()
            || self.lights_on
            || self.pending_screen.is_some()
            || self.candidate_picker.is_some()
        {
            return Answer::Pass;
        }
        let shown = self.shown_features();
        let was_carrying = self.edit.carrying();
        let before = self.edit.clone();
        let answer = crate::canvas::parts_edit::key(&mut self.edit, &shown, key);
        match (was_carrying, self.edit.carrying()) {
            (false, true) => {
                self.carry_base = self.picture.as_ref().map(|(_, picture)| picture.clone());
                self.lifted = Some(crate::clock::now());
                self.landed = None;
                self.carry_pictures.clear();
            }
            // Put down over the feature it came from: it lands in place.
            (true, false) if answer == Answer::Took => self.land(),
            _ => {}
        }
        edit_sound(&before, &self.edit, &answer, key);
        if answer != Answer::Pass {
            self.just_saved = false;
        }
        answer
    }

    /// `true` once the picture began to build itself on screen.
    pub fn has_begun(&self) -> bool {
        self.shown_since.get().is_some()
    }

    fn land(&mut self) {
        self.carry_base = None;
        self.lifted = None;
        self.landed = Some(crate::clock::now());
    }

    /// The picture before the carried block was lifted.
    pub fn carry_base(&self) -> Option<Rc<PartsPicture>> {
        self.carry_base.clone()
    }

    /// The keys of the features the carried block can hover over, in
    /// the order of `Tab`. Empty when no block is carried.
    pub fn carry_keys(&self) -> Vec<String> {
        if !self.edit.carrying() {
            return Vec::new();
        }
        self.shown_features().into_iter().map(|s| s.key).collect()
    }

    /// `true` once the pictures of a carry are made.
    pub fn has_carry_pictures(&self) -> bool {
        !self.carry_pictures.is_empty()
    }

    /// The picture for each feature the carried block can hover over.
    pub fn set_carry_pictures(&mut self, pictures: Vec<(String, Rc<PartsPicture>)>) {
        self.carry_pictures = pictures;
    }

    /// The picture with the carried block over feature `key`.
    pub fn carry_picture(&self, key: &str) -> Option<Rc<PartsPicture>> {
        self.carry_pictures
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, picture)| picture.clone())
    }

    /// The carried block hovers over another feature: `picture` shows it
    /// where it would stand there. `closes` lets the others move from
    /// their old places.
    pub fn carry_shows(&mut self, picture: Rc<PartsPicture>, closes: bool) {
        let Some((root, old)) = self.picture.take() else {
            return;
        };
        self.closing = closes.then(|| (old, crate::clock::now()));
        self.picture = Some((root, picture));
        self.pointed = None;
    }

    /// `Esc`: the carried block goes back where it stood.
    pub fn put_back(&mut self, closes: bool) {
        if let Some(base) = self.carry_base.take() {
            self.carry_shows(base, closes);
        }
        self.land();
    }

    /// The store kept a move: the picture as it is now, with the block
    /// landing where it was put.
    pub fn moved(&mut self, root: &Path, picture: Option<PartsPicture>) {
        self.picture = picture
            .map(|picture| (root.to_path_buf(), Rc::new(picture)))
            .or(self.picture.take());
        self.closing = None;
        self.hiding = None;
        self.pointed = None;
        self.land();
        self.keep_edit();
        let out = self.picture_out_of_date();
        self.apply_out_of_date(out, false);
    }

    /// Feature `key` begins to sink; the view hides it in the store once
    /// it is down.
    pub fn begin_hiding(&mut self, key: &str) {
        let ground = self.features().and_then(|features| {
            crate::canvas::parts_edit::ground_of(&features.scene, &features.said.explained, key)
        });
        self.hiding = ground.map(|g| (g, crate::clock::now()));
    }

    /// The store refused to hide the feature: it rises back at once, and
    /// stays selected with the store's sentence next to its name.
    pub fn hide_refused(&mut self, key: &str, sentence: &str) {
        self.hiding = None;
        self.edit = crate::canvas::parts_edit::FeatureEdit {
            selected: Some(key.to_string()),
            ..Default::default()
        };
        self.edit.refuse(sentence);
        self.keep_edit();
    }

    /// The store refused to move function `id`: the block is back where it
    /// stood, and it stays selected in its feature with the store's
    /// sentence next to it.
    pub fn move_refused(&mut self, id: &str, sentence: &str) {
        let from = self
            .shown_features()
            .into_iter()
            .find(|shown| shown.blocks.iter().any(|block| block == id));
        if let Some(from) = from {
            self.edit = crate::canvas::parts_edit::FeatureEdit {
                selected: Some(from.key),
                block: Some(id.to_string()),
                ..Default::default()
            };
        }
        self.edit.refuse(sentence);
    }

    /// The place of feature `key` in `Explained::features`.
    pub fn feature_place(&self, key: &str) -> Option<usize> {
        self.features()?
            .said
            .explained
            .features
            .iter()
            .position(|feature| feature.key == key)
    }

    fn hide_share(&self) -> Option<(usize, f32)> {
        self.hiding.map(|(g, began)| {
            let share = crate::clock::since(began).as_secs_f32() / HIDE_LEN.as_secs_f32();
            (g, share.min(1.0))
        })
    }

    /// Seconds since the carried block was lifted, and since a block was
    /// put down.
    fn lift_times(&self) -> (Option<f32>, Option<f32>) {
        let lifted = self
            .lifted
            .filter(|_| self.edit.carrying())
            .map(|at| crate::clock::since(at).as_secs_f32());
        let landed = self
            .landed
            .map(|at| crate::clock::since(at).as_secs_f32())
            .filter(|&s| s < LAND_LEN.as_secs_f32());
        (lifted, landed)
    }

    fn close_share(&self) -> Option<(Rc<PartsPicture>, f32)> {
        self.closing.as_ref().and_then(|(old, began)| {
            let share = crate::clock::since(*began).as_secs_f32() / CLOSE_LEN.as_secs_f32();
            (share < 1.0).then(|| (old.clone(), share))
        })
    }

    /// The folder of the picture's project. For the tests.
    #[cfg(test)]
    pub fn root(&self) -> Option<&Path> {
        self.picture.as_ref().map(|(root, _)| root.as_path())
    }

    /// The picture of `root`, when it has one.
    pub fn picture(&self, root: &Path) -> Option<Rc<PartsPicture>> {
        self.picture
            .as_ref()
            .filter(|(built_for, _)| built_for == root)
            .map(|(_, picture)| picture.clone())
    }

    /// `true` when the project has a bespoke 3D picture ready to draw.
    pub fn shows(&self, root: &Path) -> bool {
        self.picture(root).is_some()
    }

    /// Updates the active non-Map tab focus state (`None` on the Map tab).
    /// When `key` changes (e.g. stepping Story stops or advancing Quiz
    /// questions), gently glides the camera back to default framing once
    /// without overriding manual user orbiting/panning on subsequent frames.
    pub fn set_tab_focus(&mut self, key: Option<u64>, focus: Option<TabFocus>, glides: bool) {
        if self.focus_key != key {
            self.focus_key = key;
            if key.is_some() {
                self.move_camera(FIRST_CAMERA, glides);
            }
        }
        if self.tab_focus.as_deref() != focus.as_ref() {
            self.tab_focus = focus.map(Rc::new);
        }
    }

    /// Returns the active scene and words currently rendered by `Parts`.
    pub fn active_scene_and_words<'a>(
        &self,
        picture: &'a PartsPicture,
    ) -> (&'a PartsScene, &'a PartsWords) {
        match picture.features.as_ref() {
            Some(features) if self.by_feature == Some(true) => (&features.scene, &features.words),
            _ => (&picture.scene, &picture.words),
        }
    }

    /// Resolves which changed file sits under `position` on the Changes tab,
    /// checking exact block, slab, or parent ground hits.
    pub fn changed_file_at(&self, position: Point<Pixels>) -> Option<String> {
        let TabFocus::Changes(changes) = self.tab_focus.as_deref()? else {
            return None;
        };
        let memo = self.memo.borrow();
        let origin = memo.origin?;
        let at = point(
            f32::from(position.x) - origin.x,
            f32::from(position.y) - origin.y,
        );
        let (_, picture) = self.picture.as_ref()?;
        let (scene, _) = self.active_scene_and_words(picture);
        let item = memo.view?.item_at(scene, at)?;
        match item {
            und_core::layout_parts::PartsItem::Block(block) => {
                let slab = SlabRef {
                    ground: block.ground,
                    slab: block.slab,
                };
                changes
                    .marks
                    .iter()
                    .find(|m| {
                        m.target == FocusTarget::Block(block)
                            || m.target == FocusTarget::Slab(slab)
                            || matches!(m.target, FocusTarget::Block(b) if b.ground == block.ground && b.slab == block.slab)
                    })
                    .or_else(|| {
                        changes
                            .marks
                            .iter()
                            .find(|m| m.target == FocusTarget::Ground(block.ground))
                    })
                    .map(|m| m.path.clone())
            }
            und_core::layout_parts::PartsItem::Slab(slab) => changes
                .marks
                .iter()
                .find(|m| {
                    m.target == FocusTarget::Slab(slab)
                        || matches!(m.target, FocusTarget::Block(b) if b.ground == slab.ground && b.slab == slab.slab)
                })
                .or_else(|| {
                    changes
                        .marks
                        .iter()
                        .find(|m| m.target == FocusTarget::Ground(slab.ground))
                })
                .map(|m| m.path.clone()),
            und_core::layout_parts::PartsItem::Ground(g) => changes
                .marks
                .iter()
                .find(|m| m.target == FocusTarget::Ground(g))
                .map(|m| m.path.clone()),
            _ => None,
        }
    }

    /// `→` on a command-line tool's picture: the next page of its
    /// commands, the first after the last. `false` when there is no other
    /// page.
    pub fn next_commands(&mut self, root: &Path) -> bool {
        let Some(picture) = self.picture(root) else {
            return false;
        };
        let Some(commands) = picture.commands.as_ref().filter(|c| c.pages.len() > 1) else {
            return false;
        };
        let next = (commands.page + 1) % commands.pages.len();
        let Some(paged) = picture.at_commands_page(next) else {
            return false;
        };
        self.picture = Some((root.to_path_buf(), Rc::new(paged)));
        self.follow = None;
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.dismiss_idle_lesson_run();
        self.selected = None;
        self.pointed = None;
        true
    }

    /// Retired: the workspace tabs always render the bespoke 3D picture rather
    /// than switching to the old building. Kept as a no-op returning `false`
    /// for callers that still probe whether a switch occurred.
    pub fn switch(&mut self, _root: &Path) -> bool {
        false
    }

    /// Replaces the loaded screenshots on the open project's picture in place
    /// without resetting camera or feature-view state.
    pub fn set_screens(&mut self, root: &Path, screens: Vec<crate::canvas::screens::LoadedScreen>) {
        let Some((built_for, picture)) = self.picture.as_ref() else {
            return;
        };
        if built_for != root {
            return;
        }
        let mut updated = (**picture).clone();
        updated.screens = screens;
        if let Some(Target::Screen(id)) = self.selected {
            if !updated.screens.iter().any(|s| s.id == id) {
                self.selected = None;
            }
        }
        self.press = None;
        self.picture = Some((built_for.clone(), Rc::new(updated)));
    }

    /// Opens the `"found in your project"` candidate picker (#286).
    pub fn begin_candidate_picker(&mut self, picker: crate::canvas::screens::CandidatePicker) {
        self.selected = None;
        self.pointed = None;
        self.press = None;
        self.edit = Default::default();
        self.block_code = None;
        self.found = None;
        self.lights_on = false;
        self.lights_since = None;
        self.screen_warning = None;
        self.pending_screen = None;
        self.candidate_picker = Some(picker);
    }

    /// Closes the `"found in your project"` candidate picker without adding anything.
    pub fn cancel_candidate_picker(&mut self) -> bool {
        self.candidate_picker.take().is_some()
    }

    /// Moves the highlighted candidate in the project picker by `by` (+1 or -1).
    pub fn step_candidate_picker(&mut self, by: isize) -> bool {
        let Some(picker) = self.candidate_picker.as_mut() else {
            return false;
        };
        let len = picker.candidates.len();
        if len <= 1 {
            return false;
        }
        let next = (picker.chosen as isize + by).rem_euclid(len as isize) as usize;
        picker.chosen = next;
        true
    }

    /// Consumes the candidate picker and returns the path at `idx`.
    pub fn take_candidate_at(&mut self, idx: usize) -> Option<PathBuf> {
        let path = self
            .candidate_picker
            .as_ref()
            .and_then(|picker| picker.candidates.get(idx))
            .map(|cand| cand.path.clone())?;
        self.candidate_picker = None;
        Some(path)
    }

    /// Consumes the candidate picker and returns the currently highlighted path.
    pub fn take_chosen_candidate(&mut self) -> Option<PathBuf> {
        let path = self
            .candidate_picker
            .as_ref()
            .and_then(|picker| picker.current())
            .map(|cand| cand.path.clone())?;
        self.candidate_picker = None;
        Some(path)
    }

    /// Enters point-at-code mode for a chosen, pasted, or dropped screenshot (#285).
    pub fn begin_pending_screen(&mut self, pending: crate::canvas::screens::PendingScreen) {
        self.selected = None;
        self.pointed = None;
        self.press = None;
        self.edit = Default::default();
        self.block_code = None;
        self.found = None;
        self.lights_on = false;
        self.lights_since = None;
        self.screen_warning = None;
        self.candidate_picker = None;
        self.pending_screen = Some(pending);
    }

    /// Cancels point-at-code mode without writing anything.
    pub fn cancel_pending_screen(&mut self) -> bool {
        self.pending_screen.take().is_some()
    }

    /// Moves the suggested block in point-at-code mode by `by` (+1 or -1).
    pub fn step_pending_screen(&mut self, by: isize) -> bool {
        let Some(pending) = self.pending_screen.as_mut() else {
            return false;
        };
        let len = pending.candidates.len();
        if len <= 1 {
            return false;
        }
        let next = (pending.chosen as isize + by).rem_euclid(len as isize) as usize;
        pending.chosen = next;
        true
    }

    /// Moves the suggested block in point-at-code mode directly to `block` on click.
    pub fn select_pending_block(&mut self, block: BlockRef) -> bool {
        let Some(pending) = self.pending_screen.as_mut() else {
            return false;
        };
        let Some(idx) = pending.candidates.iter().position(|c| c.block == block) else {
            return false;
        };
        pending.chosen = idx;
        true
    }

    /// The id of the currently selected screenshot, if one is selected and
    /// present on the active picture.
    pub fn selected_screen_id(&self) -> Option<i64> {
        let Target::Screen(id) = self.selected? else {
            return None;
        };
        let (_, picture) = self.picture.as_ref()?;
        picture.screens.iter().any(|s| s.id == id).then_some(id)
    }

    /// Active screenshot ids on the current scene, in deterministic order.
    pub fn active_screen_ids(&self) -> Vec<i64> {
        let Some((_, picture)) = self.picture.as_ref() else {
            return Vec::new();
        };
        if picture.screens.is_empty() {
            return Vec::new();
        }
        let scene = match picture.features.as_ref() {
            Some(features) if self.by_feature == Some(true) => &features.scene,
            _ => &picture.scene,
        };
        crate::canvas::screens::active_screens(scene, &picture.screens)
            .into_iter()
            .map(|(s, _)| s.id)
            .collect()
    }

    /// Moves keyboard selection across active screenshots (`+1` or `-1`).
    pub fn select_screen_step(&mut self, by: isize) -> bool {
        let ids = self.active_screen_ids();
        if ids.is_empty() {
            return false;
        }
        let next_idx = match self.selected {
            Some(Target::Screen(id)) => match ids.iter().position(|&x| x == id) {
                Some(idx) if ids.len() > 1 => {
                    (idx as isize + by).rem_euclid(ids.len() as isize) as usize
                }
                Some(_) => return false,
                None => 0,
            },
            _ => {
                if by < 0 {
                    ids.len() - 1
                } else {
                    0
                }
            }
        };
        self.selected = Some(Target::Screen(ids[next_idx]));
        true
    }

    /// While the picture by feature changes its look: the old picture,
    /// and seconds since the change began.
    pub fn fading(&self) -> Option<(Rc<PartsPicture>, f32)> {
        // Before the new look's first frame, the change has not begun.
        let since = self
            .shown_since
            .get()
            .map_or(0.0, |since| crate::clock::since(since).as_secs_f32());
        let old = self.old_look.clone()?;
        (since < crate::canvas::parts_looks::LOOK_CHANGE && self.by_feature != Some(false))
            .then_some((old, since))
    }

    /// Seconds since the picture first showed for this project. The first
    /// call starts the clock, so the build plays when it is first seen.
    pub fn seconds(&self) -> f32 {
        let since = self.shown_since.get().unwrap_or_else(|| {
            let now = crate::clock::now();
            self.shown_since.set(Some(now));
            now
        });
        crate::clock::since(since).as_secs_f32()
    }

    /// The pressed key and seconds since it went down, while its button
    /// still moves.
    pub fn press_now(&self) -> Option<(ActionKey, f32)> {
        self.press
            .map(|(key, at)| (key, crate::clock::since(at).as_secs_f32()))
            .filter(|(_, since)| *since < 1.0)
    }

    /// Number of bridges currently eligible for idle bridge-light animations
    /// (zero while following a way, showing found places, or on a scene with
    /// no bridges).
    fn idle_bridge_count(&self) -> usize {
        if self.follow.is_some() || self.found.is_some() {
            return 0;
        }
        let Some((_, picture)) = self.picture.as_ref() else {
            return 0;
        };
        if self.shows_by_feature() {
            picture
                .features
                .as_ref()
                .map_or(0, |f| f.scene.bridges.len())
        } else {
            picture.scene.bridges.len()
        }
    }

    /// `true` when `canvas_pt` (in canvas-local coords) is within `LIGHT_REACH`
    /// of any currently drawn glass button or code tray.
    fn pointer_near_glass(&self, canvas_pt: Pt) -> bool {
        let reach = crate::canvas::parts_buttons::LIGHT_REACH + 32.0;
        let memo = self.memo.borrow();
        if let Some(tray) = memo.tray {
            let dx = (tray.origin.x - canvas_pt.x)
                .max(0.0)
                .max(canvas_pt.x - (tray.origin.x + tray.size.width));
            let dy = (tray.origin.y - canvas_pt.y)
                .max(0.0)
                .max(canvas_pt.y - (tray.origin.y + tray.size.height));
            if dx.hypot(dy) <= reach {
                return true;
            }
        }
        for h in &memo.hits {
            if matches!(h.target, Target::Key(_)) {
                let cx = h.area.origin.x + h.area.size.width * 0.5;
                let cy = h.area.origin.y + h.area.size.height * 0.5;
                if (canvas_pt.x - cx).hypot(canvas_pt.y - cy) <= reach {
                    return true;
                }
            }
        }
        false
    }

    /// `true` when glass buttons or a code tray are currently visible on the
    /// canvas and react to pointer light/parallax.
    fn has_visible_glass(&self) -> bool {
        let memo = self.memo.borrow();
        memo.tray.is_some()
            || memo.hits.iter().any(|h| matches!(h.target, Target::Key(_)))
            || self.follow.is_some()
            || self.block_code.is_some()
            || self.hover_feature.is_some()
    }

    /// Tracks window active/inactive transitions so reactivation refreshes
    /// cached macOS Reduce Motion and deactivation cancels stale presses/timers.
    pub fn sync_window_active(&mut self, active: bool) {
        let was = self.was_window_active.replace(active);
        if active && !was {
            crate::platform::refresh_system_reduce_motion();
        } else if !active && was {
            let now = self.now_ms();
            self.buttons.cancel_press(now);
            self.items.cancel_press(now);
            self.clear_wake();
        }
    }

    /// `true` if a one-shot wake timer is already armed close to `target`.
    pub fn has_wake_near(&self, target: Instant) -> bool {
        self.wake_timer.has_near(target)
    }

    /// Arms (or replaces) the one-shot wake timer for quiet pauses and carets.
    pub fn set_wake(&mut self, target: Instant, task: gpui::Task<()>) {
        self.wake_timer.set(target, task);
    }

    /// Cancels any pending one-shot wake timer.
    pub fn clear_wake(&mut self) {
        self.wake_timer.clear();
    }

    /// Time until the next discrete wake event (a bridge light starting after
    /// its 1.0s quiet pause, or a blinking caret flipping) when `keeps_moving`
    /// is `false`. Returns `None` when inactive, under `reduce_motion`, or when
    /// nothing on the picture needs a future wakeup.
    pub fn next_wake_delay(&self, reduce_motion: bool, window_active: bool) -> Option<Duration> {
        if !window_active || reduce_motion {
            return None;
        }
        let t = self
            .shown_since
            .get()
            .map_or(0.0, |since| crate::clock::since(since).as_secs_f32());
        let mut best: Option<Duration> = None;
        let mut consider = |d: Duration| {
            if d > Duration::ZERO {
                best = Some(match best {
                    Some(cur) => cur.min(d),
                    None => d,
                });
            }
        };
        if let Some(delay) =
            crate::anim::motion::next_bridge_light_delay(t, self.idle_bridge_count(), false)
        {
            consider(delay);
        }
        if self.edit.typing() || self.at_feature_last_stop() {
            consider(crate::anim::motion::next_caret_flip_delay(t));
        }
        best
    }

    /// `true` while the picture must be drawn again right away.
    pub fn keeps_moving(&self, reduce_motion: bool, window_active: bool) -> bool {
        if !window_active {
            return false;
        }
        let t = self
            .shown_since
            .get()
            .map_or(0.0, |since| crate::clock::since(since).as_secs_f32());
        let build_or_press = frame_moves(t, reduce_motion, self.press_now());
        let idle =
            crate::anim::motion::bridge_lights_moving(t, self.idle_bridge_count(), reduce_motion);
        let buttons = self.buttons.moving_for(self.now_ms(), reduce_motion);
        let items = self.items.moving_for(self.now_ms(), reduce_motion);
        let transition = self.transition_share(reduce_motion).is_some();
        let glass = self.glass_moves.get();
        let step = self.follow.is_some_and(|follow| {
            !reduce_motion
                && follow.came_from.is_some()
                && crate::clock::since(follow.step_at).as_secs_f32() < LIGHT_TRIP + 0.1
        });
        // The code tray: its drop, its glide and its resizing.
        let tray = self.follow.is_some_and(|follow| {
            crate::clock::since(follow.began).as_secs_f32() < 1.0
                || crate::clock::since(follow.step_at).as_secs_f32() < 0.6
        }) || self
            .tray_left
            .is_some_and(|(_, _, when)| crate::clock::since(when).as_secs_f32() < 1.0)
            || self
                .block_code
                .as_ref()
                .is_some_and(|(_, _, when, _)| crate::clock::since(*when).as_secs_f32() < 1.0);
        let lights_anim = self.shows_lights()
            && !reduce_motion
            && self.lights_since.is_some_and(|since| {
                let lit = self.lights.as_ref().map_or(0, |c| c.view.lit.len());
                let end = crate::canvas::lights::LIGHT_STEP * lit as f32
                    + crate::canvas::lights::LIGHT_LEN
                    + 0.8;
                crate::clock::since(since).as_secs_f32() < end
            });
        build_or_press
            || idle
            || buttons
            || items
            || transition
            || glass
            || step
            || tray
            || lights_anim
            || self.reframe_share().is_some()
            || self.glide_running()
            || self.memo.borrow().following
            || (!reduce_motion
                && (self.hiding.is_some()
                    || self.close_share().is_some()
                    || self
                        .lifted
                        .is_some_and(|at| crate::clock::since(at) < LIFT_LEN)
                    || self.lift_times().1.is_some()))
    }

    /// How far the picture has glided to its new width, while it does.
    fn reframe_share(&self) -> Option<(f32, f32)> {
        let (from, began) = self.reframe?;
        let share = crate::clock::since(began).as_secs_f32() * 1000.0 / CAMERA_GLIDE_MS as f32;
        (share < 1.0).then_some((from, share))
    }

    /// The reading panel comes or goes: the picture glides from the width
    /// it has now.
    fn start_reframe(&mut self) {
        if let Some((width, _)) = self.memo.borrow().room {
            self.reframe = Some((width, crate::clock::now()));
        }
    }

    // -----------------------------------------------------------------
    // Following a request
    // -----------------------------------------------------------------

    /// Starts following the request of `bridge`. `false` when it has no
    /// way.
    pub fn start_following(&mut self, bridge: usize) -> bool {
        let Some((_, picture)) = self.picture.as_ref() else {
            return false;
        };
        if picture.ways.get(bridge).is_none_or(Option::is_none) {
            return false;
        }
        self.begin(WayAt::Request(bridge));
        true
    }

    /// Follows the way `at`, from its first stop.
    fn begin(&mut self, at: WayAt) {
        self.begin_at(at, 0);
    }

    /// Follows the way `at`, starting at `stop`. When switching between ways
    /// inside an active walk, keeps the current tray open and preserves the
    /// pointer's hover target instead of flashing it off.
    fn begin_at(&mut self, at: WayAt, stop: usize) {
        let was_following = self.follow.is_some();
        let camera_before = self
            .follow
            .map_or_else(|| self.camera_now(), |follow| follow.camera_before);
        let began = self.follow.map_or_else(Instant::now, |follow| follow.began);
        if at != WayAt::Lesson {
            self.lesson = None;
        }
        if at != WayAt::Change {
            self.change = None;
        }
        self.walk_left = None;
        // A block's code makes room for the walk's.
        self.block_code = None;
        self.tray_left = None;
        self.dismiss_idle_lesson_run();
        self.pending_screen = None;
        self.candidate_picker = None;
        self.screen_warning = None;
        if !was_following {
            self.start_reframe();
        }
        self.follow = Some(FollowState {
            way: at,
            stop,
            scroll: 0,
            step_at: crate::clock::now(),
            came_from: None,
            camera_before,
            began,
            changed: None,
            warning_expanded: false,
        });
        self.selected = None;
        if !was_following {
            self.pointed = None;
        }
        self.walk_explain = WalkExplain::default();
    }

    /// Toggles whether the active walkthrough stop's warning/note pill is expanded.
    pub fn toggle_walk_warning_expanded(&mut self) {
        if let Some(follow) = self.follow.as_mut() {
            follow.warning_expanded = !follow.warning_expanded;
        }
    }

    /// `true` when a walkthrough is active and its stop's warning/note pill is expanded.
    pub fn walk_warning_expanded(&self) -> bool {
        self.follow.is_some_and(|f| f.warning_expanded)
    }

    /// Returns the active code tray's `(relative_path, line)` when a walk step
    /// or block code tray is open, for the `"Open file"` tray header action.
    pub fn active_tray_file(&self) -> Option<(String, u32)> {
        if let (Some(way), Some(follow)) = (self.way(), self.follow) {
            if let Some(stop) = way.stops.get(follow.stop) {
                return Some((stop.path.clone(), stop.line.max(1)));
            }
        }
        if let Some((code, _, _, closing)) = &self.block_code {
            if !*closing {
                let line = code.code.first().map_or(1, |(n, _)| (*n).max(1));
                return Some((code.path.clone(), line));
            }
        }
        None
    }

    // -----------------------------------------------------------------
    // The picture by feature
    // -----------------------------------------------------------------

    /// How far a look/view transition has progressed (`0.0..1.0`, eased),
    /// or `None` when settled or under Motion: Less.
    pub fn transition_share(&self, reduce_motion: bool) -> Option<(Rc<PartsPicture>, bool, f32)> {
        if reduce_motion {
            return None;
        }
        let tr = self.view_transition.as_ref()?;
        let elapsed = crate::clock::since(tr.began).as_secs_f32();
        if elapsed >= VIEW_TRANSITION_SECS {
            return None;
        }
        Some((
            tr.old_picture.clone(),
            tr.old_by_feature,
            ease_out_cubic((elapsed / VIEW_TRANSITION_SECS).clamp(0.0, 1.0)),
        ))
    }

    /// Shows the picture by feature. `false` when no agent explained the
    /// project.
    pub fn show_by_feature(&mut self) -> bool {
        self.tray_left = None;
        let explained = self
            .picture
            .as_ref()
            .is_some_and(|(_, picture)| picture.features.is_some());
        if !explained {
            return false;
        }
        let was_by_feature = self.by_feature == Some(true);
        if !was_by_feature && self.has_begun() && !crate::platform::reduce_motion_enabled() {
            if let Some((_, picture)) = self.picture.as_ref() {
                self.view_transition = Some(ViewTransition {
                    old_picture: picture.clone(),
                    old_by_feature: false,
                    began: crate::clock::now(),
                });
            }
        } else if crate::platform::reduce_motion_enabled() {
            self.view_transition = None;
        }
        self.follow = None;
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.dismiss_idle_lesson_run();
        self.tour = false;
        self.found = None;
        self.selected = None;
        self.pointed = None;
        self.by_feature = Some(true);
        if !was_by_feature {
            self.entered_by_feature = true;
        }
        true
    }

    /// Consumes the "just entered the picture by feature" flag, so
    /// auto-update under `SpendRule::GoAhead` checks once per entry.
    pub fn take_entered_by_feature(&mut self) -> bool {
        std::mem::take(&mut self.entered_by_feature)
    }

    /// Computes board B6's out-of-date summary from the loaded picture
    /// (with estimate 0 until `set_out_of_date` supplies the store's
    /// `update_estimate`).
    fn picture_out_of_date(&self) -> Option<OutOfDate> {
        let features = self.features()?;
        let estimate = self.out_of_date.as_ref().map_or(0, |o| o.estimate);
        OutOfDate::of(&features.said.explained, estimate)
    }

    /// Updates `out_of_date` from a freshly computed value (e.g. with
    /// `update_estimate` from `start_scan` or `reload_map`). When
    /// `files_changed` is `true`, any earlier `Esc` "Later" dismissal is
    /// cleared so B6 shows again on the next file change.
    pub fn set_out_of_date(&mut self, out: Option<OutOfDate>, files_changed: bool) {
        self.apply_out_of_date(out, files_changed);
    }

    fn apply_out_of_date(&mut self, out: Option<OutOfDate>, files_changed: bool) {
        let current_gone: BTreeSet<&str> = out
            .as_ref()
            .map(|o| o.gone.iter().map(String::as_str).collect())
            .unwrap_or_default();
        self.acknowledged_gone
            .retain(|key| current_gone.contains(key.as_str()));
        let out = out.and_then(|mut o| {
            o.gone.retain(|key| !self.acknowledged_gone.contains(key));
            if o.features.is_empty() && o.gone.is_empty() {
                None
            } else {
                Some(o)
            }
        });
        match &out {
            None => self.dismissed_stale = None,
            Some(_) if files_changed => self.dismissed_stale = None,
            Some(o) => {
                if let Some(dismissed) = &self.dismissed_stale {
                    if !stale_markers(o).is_subset(dismissed) {
                        self.dismissed_stale = None;
                    }
                }
            }
        }
        self.out_of_date = out;
        if self.active_out_of_date().is_some() && !self.edit.typing() && !self.edit.carrying() {
            self.edit = Default::default();
        }
    }

    /// Board B6's out-of-date info when not dismissed, regardless of whether
    /// the picture by feature is currently on screen (e.g. while `ways_in`
    /// is showing).
    pub fn pending_out_of_date(&self) -> Option<&OutOfDate> {
        let out = self.out_of_date.as_ref()?;
        if let Some(dismissed) = &self.dismissed_stale {
            if stale_markers(out).is_subset(dismissed) {
                return None;
            }
        }
        Some(out)
    }

    /// Board B6's out-of-date info when B6 should currently show: only on
    /// the picture by feature, never during a run, never on the exact
    /// picture, never while walking/searching/typing/carrying, and never
    /// when dismissed with `Esc` "Later" for this stale set.
    pub fn active_out_of_date(&self) -> Option<&OutOfDate> {
        if !self.shows_by_feature()
            || self.explain.is_some()
            || self.follow.is_some()
            || self.found.is_some()
            || self.edit.typing()
            || self.edit.carrying()
            || self.lights_on
        {
            return None;
        }
        self.pending_out_of_date()
    }

    /// `Esc` "Later" on board B6: hides B6 until another file changes.
    pub fn dismiss_out_of_date(&mut self) -> bool {
        let Some(out) = self.active_out_of_date() else {
            return false;
        };
        self.dismissed_stale = Some(stale_markers(out));
        true
    }

    /// Records gone features handled without asking an agent, so B6 does
    /// not reappear for them while they remain absent from the map.
    pub fn acknowledge_gone(&mut self, gone: Vec<String>) {
        self.acknowledged_gone.extend(gone);
        let out = self.out_of_date.clone();
        self.apply_out_of_date(out, false);
    }

    /// `true` when the loaded picture has only feature areas (no exact
    /// picture to fall back to).
    fn by_feature_only(&self) -> bool {
        self.picture
            .as_ref()
            .is_some_and(|(_, picture)| !picture.has_exact() && picture.features.is_some())
    }

    /// `true` while the picture by feature shows.
    pub fn shows_by_feature(&self) -> bool {
        self.by_feature == Some(true)
    }

    /// Updates the cached "lights on" view for the open project.
    pub fn set_lights(&mut self, cache: Option<LightsCache>) {
        self.lights = cache.map(Rc::new);
        if self.lights.is_none() {
            self.lights_on = false;
            self.lights_since = None;
        }
    }

    /// `true` while board C2 ("lights on") is currently shown.
    pub fn shows_lights(&self) -> bool {
        self.lights_on
            && self.shows_by_feature()
            && self.follow.is_none()
            && self.found.is_none()
            && self.explain.is_none()
            && self.lights.is_some()
    }

    /// `true` when at least one feature is lit.
    #[cfg(test)]
    pub fn has_lit(&self) -> bool {
        self.lights
            .as_ref()
            .is_some_and(|cache| !cache.lights.lit_features.is_empty())
    }

    /// Turns board C2 ("lights on") on or off. `false` when nothing changed.
    pub fn set_lights_on(&mut self, on: bool) -> bool {
        if on {
            if !self.shows_by_feature() || self.lights.is_none() || self.explain.is_some() {
                return false;
            }
            self.edit = Default::default();
            self.selected = None;
            self.pointed = None;
            self.found = None;
            self.block_code = None;
            self.pending_screen = None;
            self.candidate_picker = None;
            self.screen_warning = None;
            self.lights_on = true;
            self.lights_since = Some(crate::clock::now());
            true
        } else if self.lights_on {
            self.lights_on = false;
            self.lights_since = None;
            true
        } else {
            false
        }
    }

    /// The key of the next feature to light up on board C2.
    pub fn lights_next_key(&self) -> Option<String> {
        self.lights
            .as_ref()?
            .lights
            .next
            .as_ref()
            .map(|next| next.key.clone())
    }

    /// Plain text of the paragraph to say out loud, when at least one feature
    /// is lit.
    pub fn lights_said_text(&self) -> Option<String> {
        let cache = self.lights.as_ref()?;
        (!cache.view.said.is_empty()).then(|| cache.paragraph.text())
    }

    /// `true` while walking a feature and standing on its last stop.
    pub fn at_feature_last_stop(&self) -> bool {
        let Some(follow) = self.follow else {
            return false;
        };
        let WayAt::Feature(_) = follow.way else {
            return false;
        };
        self.way()
            .is_some_and(|way| follow.stop + 1 >= way.stops.len())
    }

    /// The key of the feature currently being walked.
    pub fn walked_feature_key(&self) -> Option<String> {
        match &self.way()?.source {
            WaySource::Feature(key) => Some(key.clone()),
            _ => None,
        }
    }

    /// Appends one typed character to the end-of-walk explanation line.
    pub fn walk_explain_push(&mut self, ch: char) {
        self.walk_explain.typing.push(ch);
        self.walk_explain.refused = None;
    }

    /// Deletes the last character of the end-of-walk explanation line.
    pub fn walk_explain_backspace(&mut self) -> bool {
        self.walk_explain.refused = None;
        self.walk_explain.typing.pop().is_some()
    }

    /// `E`: the exact picture in place of the picture by feature, and
    /// back. `false` when the picture by feature was not shown.
    pub fn switch_exact(&mut self) -> bool {
        let Some(by_feature) = self.by_feature else {
            return false;
        };
        self.tray_left = None;
        if !self
            .picture
            .as_ref()
            .is_some_and(|(_, picture)| picture.has_exact())
        {
            return false;
        }
        self.follow = None;
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.dismiss_idle_lesson_run();
        self.selected = None;
        self.pointed = None;
        self.block_code = None;
        self.tray_grab = None;
        if let Some(base) = self.carry_base.take() {
            if let Some((root, _)) = self.picture.take() {
                self.picture = Some((root, base));
            }
        }
        self.edit = Default::default();
        self.hiding = None;
        self.closing = None;
        self.lifted = None;
        self.landed = None;
        self.carry_pictures.clear();
        self.hover_feature = None;
        self.hover_out.set(None);
        *self.morph_state.borrow_mut() = MorphState::default();
        self.walk_explain = WalkExplain::default();
        self.pending_screen = None;
        self.candidate_picker = None;
        self.screen_warning = None;
        self.just_saved = false;
        if by_feature {
            self.lights_on = false;
            self.lights_since = None;
        }
        if !crate::platform::reduce_motion_enabled() {
            if let Some((_, picture)) = self.picture.as_ref() {
                self.view_transition = Some(ViewTransition {
                    old_picture: picture.clone(),
                    old_by_feature: by_feature,
                    began: crate::clock::now(),
                });
            }
        } else {
            self.view_transition = None;
        }
        self.by_feature = Some(!by_feature);
        if !by_feature {
            self.entered_by_feature = true;
        }
        true
    }

    /// `true` when feature `feature` (index in `Explained::features`) has a walk.
    pub fn feature_has_walk(&self, feature: usize) -> bool {
        self.picture
            .as_ref()
            .and_then(|(_, picture)| picture.features.as_ref())
            .and_then(|features| features.walks.get(feature))
            .is_some_and(|walk| !walk.stops.is_empty())
    }

    /// `true` when ground `g` on the picture by feature has a walk.
    pub fn ground_has_walk(&self, g: usize) -> bool {
        self.features()
            .and_then(|f| f.scene.grounds.get(g)?.feature)
            .is_some_and(|feature| self.feature_has_walk(feature))
    }

    /// The ground index `g` displaying feature `feature`, when shown.
    pub fn feature_ground(&self, feature: usize) -> Option<usize> {
        self.features()?
            .scene
            .grounds
            .iter()
            .position(|ground| ground.feature == Some(feature))
    }

    /// Walks feature `feature` (its place in `Explained::features`), from
    /// its first stop. `false` when it has no stop or the picture by
    /// feature does not show.
    pub fn start_walk(&mut self, feature: usize) -> bool {
        if !self.shows_by_feature() {
            return false;
        }
        if !self.feature_has_walk(feature) {
            return false;
        }
        self.tour = false;
        self.just_saved = false;
        self.begin(WayAt::Feature(feature));
        true
    }

    /// What `key` does on the picture by feature, while a feature is
    /// walked, and on the exact picture shown in its place. `None` when
    /// these screens leave the key to the picture's other keys.
    pub fn feature_key(&self, key: &str) -> Option<FeatureKey> {
        let walking = self
            .follow
            .is_some_and(|follow| matches!(follow.way, WayAt::Feature(_)));
        if walking {
            let at_last = self
                .way()
                .zip(self.follow)
                .is_some_and(|(way, follow)| follow.stop + 1 >= way.stops.len());
            return Some(match key {
                "right" if !at_last => FeatureKey::Press(ActionKey::Next),
                "enter" if !at_last => FeatureKey::Press(ActionKey::Next),
                "enter" => FeatureKey::Press(ActionKey::KeepSaid),
                "g" => FeatureKey::Press(ActionKey::GotIt),
                "left" => FeatureKey::Press(ActionKey::Back),
                "r" => return None,
                _ => FeatureKey::Nothing,
            });
        }
        match self.by_feature {
            Some(true) if self.follow.is_none() && self.found.is_none() => {
                if self.lights_on {
                    return Some(match key {
                        "enter" if self.lights_next_key().is_some() => {
                            FeatureKey::Press(ActionKey::LightUp)
                        }
                        "c" if self.lights_said_text().is_some() => {
                            FeatureKey::Press(ActionKey::CopySaid)
                        }
                        "l" => FeatureKey::Press(ActionKey::HideLights),
                        "r" | "q" | "b" => return None,
                        _ => FeatureKey::Nothing,
                    });
                }
                if self.active_out_of_date().is_some() {
                    return Some(match key {
                        "enter" => FeatureKey::Press(ActionKey::Update),
                        "escape" => FeatureKey::Press(ActionKey::Later),
                        "l" if self.lights.is_some() => FeatureKey::Press(ActionKey::Lights),
                        "e" if self
                            .picture
                            .as_ref()
                            .is_some_and(|(_, picture)| picture.has_exact()) =>
                        {
                            FeatureKey::Press(ActionKey::Exact)
                        }
                        "r" | "q" | "b" => return None,
                        _ => FeatureKey::Nothing,
                    });
                }
                Some(match key {
                    "enter" => FeatureKey::Press(ActionKey::Walk),
                    "c" if self.edit.selected.is_none() && self.can_continue() => {
                        FeatureKey::Press(ActionKey::Continue)
                    }
                    "s" => FeatureKey::Press(ActionKey::AddScreen),
                    "l" if self.lights.is_some() => FeatureKey::Press(ActionKey::Lights),
                    "delete" | "backspace" if self.selected_screen_id().is_some() => {
                        FeatureKey::Press(ActionKey::RemoveScreen)
                    }
                    "e" if self
                        .picture
                        .as_ref()
                        .is_some_and(|(_, picture)| picture.has_exact()) =>
                    {
                        FeatureKey::Press(ActionKey::Exact)
                    }
                    "u" if self.hid.is_some() => FeatureKey::Press(ActionKey::ShowAgain),
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" => {
                        let number = key.parse::<usize>().unwrap_or(1);
                        match self.features().and_then(|f| f.feature_at(number)) {
                            Some(feature) => FeatureKey::Walk(feature),
                            None => FeatureKey::Nothing,
                        }
                    }
                    "left" | "right" | "up" | "down"
                        if self.edit.selected.is_none() && !self.active_screen_ids().is_empty() =>
                    {
                        return None;
                    }
                    "r" | "q" | "b" => return None,
                    _ => FeatureKey::Nothing,
                })
            }
            Some(false) if key == "e" && self.follow.is_none() && self.found.is_none() => {
                Some(FeatureKey::Press(ActionKey::ByFeature))
            }
            None if key == "e" && self.offers_again() => {
                Some(FeatureKey::Press(ActionKey::ByFeature))
            }
            _ => None,
        }
    }

    /// The keys of the shown features still missing a way after an earlier
    /// explain run stopped early (`PartsPicture::stopped_missing`, #427).
    pub fn stopped_missing_ways(&self) -> &[String] {
        self.picture
            .as_ref()
            .filter(|(_, picture)| !picture.foreign)
            .map_or(&[], |(_, picture)| picture.stopped_missing.as_slice())
    }

    /// `true` when the feature picture can offer `Continue` to finish
    /// missing ways after a stopped run: there are missing ways, an agent
    /// is chosen, the map is ours, and nothing else is taking over.
    pub fn can_continue(&self) -> bool {
        self.can_offer
            && self.shows_by_feature()
            && self.explain.is_none()
            && self.follow.is_none()
            && self.found.is_none()
            && !self.lights_on
            && self.active_out_of_date().is_none()
            && !self.stopped_missing_ways().is_empty()
    }

    /// The exact picture of a project no agent explained yet, with nothing
    /// else going on, while an agent can be offered: "What it does" (E)
    /// brings the offer back.
    pub fn offers_again(&self) -> bool {
        self.can_offer
            && self.by_feature.is_none()
            && self.explain.is_none()
            && self.lesson_run.is_none()
            && self.follow.is_none()
            && self.found.is_none()
            && self.picture.as_ref().is_some_and(|(_, picture)| {
                picture.features.is_none() && picture.commands.is_none()
            })
    }

    /// Runs an action of the picture by feature. `false` when it changed
    /// nothing.
    pub fn run_feature_action(&mut self, key: ActionKey) -> bool {
        match key {
            ActionKey::Walk => match self.features().and_then(FeaturePicture::lead) {
                Some(lead) => self.start_walk(lead),
                None => false,
            },
            ActionKey::Exact | ActionKey::ByFeature => self.switch_exact(),
            ActionKey::GotIt => self.leave(false),
            ActionKey::Next => self.step(1),
            ActionKey::Back => self.step(-1),
            _ => false,
        }
    }

    /// The key of the feature drawn on ground `g`, on the picture by feature.
    fn feature_key_of_ground(&self, g: usize) -> Option<String> {
        let features = self.features()?;
        let f = features.scene.grounds.get(g)?.feature?;
        Some(features.said.explained.features.get(f)?.key.clone())
    }

    /// Selects feature ground `g` on the picture by feature. Used when
    /// clicking a hovered feature's `Rename` or `Hide` button while no
    /// feature is selected yet.
    pub fn select_feature_ground(&mut self, g: usize) -> bool {
        if !self.shows_by_feature() || self.follow.is_some() {
            return false;
        }
        let Some(picture) = self.picture.as_ref().map(|(_, picture)| picture.clone()) else {
            return false;
        };
        let Some(features) = picture.features.as_ref() else {
            return false;
        };
        let selected = self
            .edit
            .select_ground(&features.scene, &features.said.explained, g);
        if selected {
            self.just_saved = false;
        }
        selected
    }

    /// While a block is carried, moves it to hover over the feature of
    /// ground `g` (a click on that feature's name).
    pub fn carry_to_ground(&mut self, g: usize) -> crate::canvas::parts_edit::Answer {
        use crate::canvas::parts_edit::Answer;
        if !self.shows_by_feature() || self.follow.is_some() || !self.edit.carrying() {
            return Answer::Pass;
        }
        let Some(to) = self.feature_key_of_ground(g) else {
            return Answer::Pass;
        };
        let shown = self.shown_features();
        let before = self.edit.clone();
        let answer = crate::canvas::parts_edit::carry_to(&mut self.edit, &shown, &to);
        if before.carry != self.edit.carry {
            crate::sound::play(crate::sound::Moment::Carry);
        }
        answer
    }

    /// A click on the picture by feature: a feature's name, or a block on
    /// its ground, selects that feature. `false` when it was not for it.
    pub fn click_feature(&mut self, target: Option<Target>) -> bool {
        if !self.shows_by_feature()
            || self.follow.is_some()
            || self.active_out_of_date().is_some()
            || self.lights_on
        {
            return false;
        }
        // While a block is carried, a click selects nothing; its buttons
        // ("put it here", "put it back") still answer as their keys.
        if self.edit.carrying() {
            return !matches!(target, Some(Target::Key(_)));
        }
        let Some(picture) = self.picture.as_ref().map(|(_, picture)| picture.clone()) else {
            return false;
        };
        let Some(features) = picture.features.as_ref() else {
            return false;
        };
        let selected = match target {
            Some(Target::Feature(g)) => {
                self.edit
                    .select_ground(&features.scene, &features.said.explained, g)
            }
            Some(Target::Block(at)) => self.edit.select_block(&features.scene, &features.said, at),
            _ => false,
        };
        if selected {
            self.just_saved = false;
        }
        selected
    }

    /// The picture by feature of the open project, when it has one.
    pub fn features(&self) -> Option<&FeaturePicture> {
        self.picture.as_ref()?.1.features.as_ref()
    }

    /// One stop on (`1`) or back (`-1`). `false` when there is none.
    pub fn step(&mut self, by: isize) -> bool {
        let Some(count) = self.way().map(|way| way.stops.len()) else {
            return false;
        };
        let Some(follow) = self.follow.as_mut() else {
            return false;
        };
        let next = follow.stop as isize + by;
        if next < 0 || next >= count as isize {
            return false;
        }
        follow.came_from = Some(follow.stop);
        follow.stop = next as usize;
        follow.scroll = 0;
        follow.step_at = crate::clock::now();
        if follow.way != WayAt::Lesson {
            follow.changed = None;
        }
        follow.warning_expanded = false;
        self.walk_explain.refused = None;
        true
    }

    /// Follows every request, one after the other, from the first.
    /// `false` when no request can be followed.
    pub fn start_tour(&mut self) -> bool {
        let Some(first) = self.picture.as_ref().and_then(|(_, p)| p.first_way()) else {
            return false;
        };
        self.tour = self.start_following(first);
        self.tour
    }

    /// The bridge of the request after the followed one, while the
    /// requests are followed one after the other; on a command-line
    /// tool's picture, of the command after the followed one.
    pub fn next_request(&self) -> Option<usize> {
        let (_, picture) = self.picture.as_ref()?;
        // On a command-line tool's picture, each command leads to the next.
        let follow = self
            .follow
            .filter(|_| self.tour || picture.commands.is_some())?;
        let WayAt::Request(bridge) = follow.way else {
            return None;
        };
        (bridge + 1..picture.ways.len()).find(|&b| picture.ways[b].is_some())
    }

    /// The bridge of the request or command before the followed one, while
    /// walking through a tour or a command-line tool's commands.
    pub fn prev_request(&self) -> Option<usize> {
        let (_, picture) = self.picture.as_ref()?;
        let follow = self
            .follow
            .filter(|_| self.tour || picture.commands.is_some())?;
        let WayAt::Request(bridge) = follow.way else {
            return None;
        };
        (0..bridge).rev().find(|&b| picture.ways[b].is_some())
    }

    /// On to the next request, from its first stop. `false` when there is
    /// none.
    pub fn go_to_next_request(&mut self) -> bool {
        match self.next_request() {
            Some(bridge) => self.start_following(bridge),
            None => false,
        }
    }

    /// Back to the previous request or command, landing on its last stop.
    /// `false` when there is none.
    pub fn go_to_prev_request(&mut self) -> bool {
        let Some(bridge) = self.prev_request() else {
            return false;
        };
        let last = self
            .picture
            .as_ref()
            .and_then(|(_, p)| p.ways.get(bridge)?.as_ref())
            .map_or(0, |way| way.stops.len().saturating_sub(1));
        self.begin_at(WayAt::Request(bridge), last);
        true
    }

    /// Steps one stop forward (`1`) or back (`-1`), seamlessly crossing into
    /// the next or previous command/request when walking a sequence.
    pub fn step_walk(&mut self, by: isize) -> bool {
        if self.step(by) {
            return true;
        }
        if by > 0 {
            self.go_to_next_request()
        } else if by < 0 {
            self.go_to_prev_request()
        } else {
            false
        }
    }

    /// Shows `code` (a clicked block's) in the tray: it grows out of the
    /// block. Following stops.
    pub fn open_block_code(&mut self, code: crate::canvas::parts_tray::BlockCode) {
        if self.follow.is_some() {
            self.leave(false);
            self.tray_left = None;
        }
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.dismiss_idle_lesson_run();
        self.block_code = Some((Rc::new(code), 0, crate::clock::now(), false));
    }

    /// The block whose code shows in the tray, while it shows.
    pub fn block_code_at(&self) -> Option<BlockRef> {
        self.block_code
            .as_ref()
            .filter(|(_, _, _, closing)| !closing)
            .map(|(code, _, _, _)| code.at)
    }

    /// The file path of the block whose code is currently open in the tray.
    pub fn open_block_path(&self) -> Option<&str> {
        self.block_code
            .as_ref()
            .filter(|(_, _, _, closing)| !closing)
            .map(|(code, _, _, _)| code.path.as_str())
    }

    /// Marks a background lesson lookup as in flight for `path` and returns
    /// its token so stale async results can be ignored.
    pub fn begin_file_lesson_lookup(&mut self, path: String) -> u64 {
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        let seq = self.lesson_lookup_seq;
        self.file_lesson = Some(FileLesson::Loading { seq, path });
        seq
    }

    /// Applies a completed background lesson lookup only if its token and
    /// path still match the currently open block. Returns `true` when state
    /// changed.
    pub fn finish_file_lesson_lookup(
        &mut self,
        seq: u64,
        path: &str,
        lesson: Option<und_core::enrich::Lesson>,
    ) -> bool {
        let matches_pending = matches!(
            &self.file_lesson,
            Some(FileLesson::Loading {
                seq: pending_seq,
                path: pending_path,
            }) if *pending_seq == seq && pending_path == path
        );
        if !matches_pending || self.lesson_lookup_seq != seq || self.open_block_path() != Some(path)
        {
            return false;
        }
        self.file_lesson = Some(FileLesson::Ready {
            path: path.to_string(),
            lesson,
        });
        true
    }

    /// Sets the loaded lesson for `path` when that file's block code tray is
    /// open (used by tests).
    #[cfg(test)]
    pub fn set_file_lesson(&mut self, path: &str, lesson: Option<und_core::enrich::Lesson>) {
        if self.open_block_path() != Some(path) {
            return;
        }
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.file_lesson = Some(FileLesson::Ready {
            path: path.to_string(),
            lesson,
        });
    }

    /// The action offered for the currently open block's file: `WalkFile`
    /// when a valid lesson is ready for it, `ExplainFile` when no lesson
    /// exists yet and an agent is set up, and `None` on a foreign map or
    /// when no agent is configured and no lesson exists.
    pub fn file_key(&self) -> Option<ActionKey> {
        if self.follow.is_some()
            || self.found.is_some()
            || self.explain.is_some()
            || self.lesson_run.is_some()
        {
            return None;
        }
        let (_, picture) = self.picture.as_ref()?;
        if picture.foreign {
            return None;
        }
        let open_path = self.open_block_path()?;
        match &self.file_lesson {
            Some(FileLesson::Ready {
                path,
                lesson: Some(_),
            }) if path == open_path => Some(ActionKey::WalkFile),
            Some(FileLesson::Ready { path, lesson: None })
                if path == open_path && self.can_offer =>
            {
                Some(ActionKey::ExplainFile)
            }
            _ => None,
        }
    }

    /// Starts walking the stored lesson loaded for the currently open block's
    /// file. Returns `false` when no valid lesson is available or the map is
    /// foreign.
    pub fn start_lesson(&mut self, index: &GraphIndex) -> bool {
        if self.file_key() != Some(ActionKey::WalkFile) {
            return false;
        }
        let Some(FileLesson::Ready {
            lesson: Some(lesson),
            ..
        }) = self.file_lesson.clone()
        else {
            return false;
        };
        self.start_lesson_with(index, lesson)
    }

    /// Starts walking `lesson`, saving any open block code tray so Done or
    /// the first Esc returns to it.
    pub fn start_lesson_with(
        &mut self,
        index: &GraphIndex,
        lesson: und_core::enrich::Lesson,
    ) -> bool {
        let Some((_, picture)) = self.picture.as_ref() else {
            return false;
        };
        if picture.foreign {
            return false;
        }
        let scene = match picture.features.as_ref() {
            Some(features) if self.by_feature == Some(true) => &features.scene,
            _ => &picture.scene,
        };
        let way = lesson_way(index, scene, &lesson.path, &lesson);
        if way.stops.is_empty() {
            return false;
        }
        let return_code = self
            .block_code
            .as_ref()
            .filter(|(_, _, _, closing)| !closing)
            .map(|(code, scroll, _, _)| (code.clone(), *scroll));
        let return_selected = self.selected;
        self.tour = false;
        self.lesson = Some(LessonWalk {
            way: Rc::new(way),
            lesson,
            return_code,
            return_selected,
        });
        self.begin(WayAt::Lesson);
        true
    }

    /// Ends an active lesson walk (Done or first Esc) and restores the file's
    /// code tray that was open before the walk started. Returns `false` when
    /// not currently walking a lesson.
    pub fn end_lesson_walk(&mut self, glides: bool) -> bool {
        if !self
            .follow
            .is_some_and(|follow| follow.way == WayAt::Lesson)
        {
            return false;
        }
        let Some(follow) = self.follow.take() else {
            return false;
        };
        self.tour = false;
        self.tray_left = None;
        let walk = self.lesson.take();
        if let Some(LessonWalk {
            return_code: Some((code, scroll)),
            return_selected,
            ..
        }) = walk
        {
            if block_still_there(self.picture.as_ref(), self.by_feature, &code) {
                self.block_code = Some((code, scroll, crate::clock::now(), false));
                self.selected = return_selected;
            }
        }
        self.start_reframe();
        self.move_camera(follow.camera_before, glides);
        true
    }

    /// Starts walking the changed hunks in `parts` on the active picture,
    /// using `said` sentences when provided (or und's own plain sentences when
    /// omitted). Returns `false` when no picture is loaded or `parts` is empty.
    pub fn start_change_walk(
        &mut self,
        index: &GraphIndex,
        parts: &[und_core::impact::ChangedPart],
        said: &[Option<String>],
    ) -> bool {
        let Some((_, picture)) = self.picture.as_ref() else {
            return false;
        };
        let scene = match picture.features.as_ref() {
            Some(features) if self.by_feature == Some(true) => &features.scene,
            _ => &picture.scene,
        };
        let way = change_way(index, scene, parts, said);
        if way.stops.is_empty() {
            return false;
        }
        self.tour = false;
        self.found = None;
        self.change = Some(Rc::new(way));
        self.begin(WayAt::Change);
        true
    }

    /// Ends an active change walk (Done or Esc). Returns `true` when a change
    /// walk was active so the caller can return to the Changes tab.
    pub fn end_change_walk(&mut self, glides: bool) -> bool {
        if !self
            .follow
            .is_some_and(|follow| follow.way == WayAt::Change)
        {
            return false;
        }
        let Some(follow) = self.follow.take() else {
            return false;
        };
        self.tour = false;
        self.tray_left = None;
        self.change = None;
        self.start_reframe();
        self.move_camera(follow.camera_before, glides);
        true
    }

    /// Esc or a click on empty canvas: the block's code flows back into
    /// it. `false` when no code shows.
    pub fn close_block_code(&mut self) -> bool {
        match &mut self.block_code {
            Some((_, _, when, closing)) if !*closing => {
                *closing = true;
                *when = crate::clock::now();
                self.file_lesson = None;
                self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
                self.dismiss_idle_lesson_run();
                true
            }
            _ => false,
        }
    }

    /// Scrolls the active walk tray (for long lesson parts) by `rows` rows.
    /// `false` when nothing moved.
    pub fn scroll_follow(&mut self, rows: i32) -> bool {
        let room = self.memo.borrow().room.unwrap_or((1424.0, 838.0));
        let Some(follow) = self.follow else {
            return false;
        };
        let most = self.way().map_or(0, |way| {
            crate::canvas::parts_tray::stop_scroll_most(way, follow.stop, room)
        }) as i32;
        if most == 0 {
            return false;
        }
        let Some(follow) = self.follow.as_mut() else {
            return false;
        };
        let next = (follow.scroll as i32 + rows).clamp(0, most) as usize;
        if next == follow.scroll {
            return false;
        }
        follow.scroll = next;
        true
    }

    /// Page Down, Page Up, and Space while walking a long lesson part.
    pub fn scroll_follow_by_page(&mut self, down: bool) -> bool {
        let room = self.memo.borrow().room.unwrap_or((1424.0, 838.0));
        let page = crate::canvas::parts_tray::block_rows(room)
            .saturating_sub(1)
            .max(1) as i32;
        self.scroll_follow(if down { page } else { -page })
    }

    /// Home and End while walking a long lesson part.
    pub fn scroll_follow_to_end(&mut self, bottom: bool) -> bool {
        self.scroll_follow(if bottom { i32::MAX / 2 } else { i32::MIN / 2 })
    }

    /// Scrolls the active walk tray so that its first visible row is `row`.
    fn set_follow_scroll(&mut self, row: usize) -> bool {
        let room = self.memo.borrow().room.unwrap_or((1424.0, 838.0));
        let Some(follow) = self.follow else {
            return false;
        };
        let most = self.way().map_or(0, |way| {
            crate::canvas::parts_tray::stop_scroll_most(way, follow.stop, room)
        });
        let Some(follow) = self.follow.as_mut() else {
            return false;
        };
        let next = row.min(most);
        let moved = next != follow.scroll;
        follow.scroll = next;
        moved
    }

    /// The wheel over the tray: the block's code scrolls by `rows`, within
    /// what there is. `false` when nothing moved.
    pub fn scroll_block_code(&mut self, rows: i32) -> bool {
        let room = self.memo.borrow().room.unwrap_or((1424.0, 838.0));
        let Some((code, scroll, _, false)) = &mut self.block_code else {
            return false;
        };
        let most = crate::canvas::parts_tray::block_scroll_most(code, room) as i32;
        let next = (*scroll as i32 + rows).clamp(0, most) as usize;
        if next == *scroll {
            return false;
        }
        *scroll = next;
        true
    }

    /// Page Down, Page Up and Space while the tray shows: the code
    /// scrolls a page (all its rows but one). `false` when nothing moved.
    pub fn scroll_block_code_by_page(&mut self, down: bool) -> bool {
        let room = self.memo.borrow().room.unwrap_or((1424.0, 838.0));
        let page = crate::canvas::parts_tray::block_rows(room)
            .saturating_sub(1)
            .max(1) as i32;
        self.scroll_block_code(if down { page } else { -page })
    }

    /// Home and End over the tray: to the first or the last row.
    pub fn scroll_block_code_to_end(&mut self, bottom: bool) -> bool {
        self.scroll_block_code(if bottom { i32::MAX / 2 } else { i32::MIN / 2 })
    }

    /// The file whose block's code shows in the tray, for the tests.
    #[cfg(test)]
    pub fn block_code_path(&self) -> Option<String> {
        self.block_code
            .as_ref()
            .filter(|(_, _, _, closing)| !closing)
            .map(|(code, _, _, _)| code.path.clone())
    }

    /// How many rows the block's code in the tray is scrolled, for the
    /// tests.
    #[cfg(test)]
    pub fn block_code_scroll(&self) -> Option<usize> {
        self.block_code.as_ref().map(|(_, scroll, _, _)| *scroll)
    }

    /// No block's code shows, at once, for the tests.
    #[cfg(test)]
    pub fn clear_block_code(&mut self) {
        self.block_code = None;
    }

    /// `true` when `position` is on the tray of code.
    pub fn over_tray(&self, position: Point<Pixels>) -> bool {
        let memo = self.memo.borrow();
        let (Some(origin), Some(tray)) = (memo.origin, memo.tray) else {
            return false;
        };
        let (x, y) = (
            f32::from(position.x) - origin.x,
            f32::from(position.y) - origin.y,
        );
        x >= tray.origin.x
            && x < tray.origin.x + tray.size.width
            && y >= tray.origin.y
            && y < tray.origin.y + tray.size.height
    }

    /// `true` while the tray of a way that ended flows back and the
    /// picture glides back to its place.
    #[cfg(test)]
    pub fn tray_leaving(&self) -> bool {
        self.follow.is_none()
            && self
                .tray_left
                .is_some_and(|(_, _, when)| crate::clock::since(when).as_secs_f32() < 0.5)
    }

    /// Stops following: the picture is as it was before.
    pub fn leave(&mut self, glides: bool) -> bool {
        self.tour = false;
        if self.found.take().is_some() {
            return true;
        }
        let Some(follow) = self.follow.take() else {
            return false;
        };
        self.lesson = None;
        self.change = None;
        self.walk_explain = WalkExplain::default();
        if matches!(follow.way, WayAt::Lesson | WayAt::Change) {
            self.tray_left = None;
        } else {
            self.tray_left = Some((follow.way, follow.stop, crate::clock::now()));
        }
        if matches!(follow.way, WayAt::Feature(_)) {
            // How far the view had come, so that it glides back from there.
            let share = self.walk_share(follow.began);
            let back =
                Duration::from_secs_f32((1.0 - share).max(0.0) * CAMERA_GLIDE_MS as f32 / 1000.0);
            self.walk_left = Some((
                follow.way,
                follow.stop,
                crate::clock::now()
                    .checked_sub(back)
                    .unwrap_or_else(Instant::now),
            ));
        }
        self.start_reframe();
        self.move_camera(follow.camera_before, glides);
        true
    }

    /// Shows the places that match typed words, the best one chosen.
    /// `false` when none of them is on the picture.
    pub fn show_found(&mut self, typed: &str, places: Vec<FoundPlace>) -> bool {
        if places.is_empty() {
            return false;
        }
        self.follow = None;
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.dismiss_idle_lesson_run();
        self.tour = false;
        self.selected = None;
        self.found = Some(Rc::new(FoundState {
            typed: typed.to_string(),
            places,
            chosen: 0,
            pinned: false,
        }));
        true
    }

    /// Chooses the next found place (`by` 1) or the one before (-1).
    pub fn choose_found(&mut self, by: isize) -> bool {
        let Some(found) = self.found.as_mut() else {
            return false;
        };
        let count = found.places.len() as isize;
        let to = (found.chosen as isize + by).clamp(0, count - 1) as usize;
        if to == found.chosen {
            return false;
        }
        Rc::make_mut(found).chosen = to;
        true
    }

    /// Chooses the found place on `on`. `false` when no place is there.
    pub fn choose_found_on(&mut self, on: StopOn) -> bool {
        let Some(found) = self.found.as_mut() else {
            return false;
        };
        let Some(at) = found.places.iter().position(|place| place.on == on) else {
            return false;
        };
        Rc::make_mut(found).chosen = at;
        true
    }

    /// Tells whether the chosen found place's file is pinned.
    pub fn set_found_pinned(&mut self, pinned: bool) {
        if let Some(found) = self.found.as_mut().filter(|found| found.pinned != pinned) {
            Rc::make_mut(found).pinned = pinned;
        }
    }

    /// The way being followed.
    pub fn way(&self) -> Option<&Way> {
        let follow = self.follow?;
        if follow.way == WayAt::Lesson {
            return self.lesson.as_ref().map(|walk| walk.way.as_ref());
        }
        if follow.way == WayAt::Change {
            return self.change.as_deref();
        }
        let (_, picture) = self.picture.as_ref()?;
        picture.way(follow.way)
    }

    /// The file and the lit line the reading panel shows.
    #[cfg(test)]
    pub fn reading(&self) -> Option<(String, u32)> {
        let follow = self.follow?;
        let stop = self.way()?.stops.get(follow.stop)?;
        Some((stop.path.clone(), stop.line))
    }

    // -----------------------------------------------------------------
    // The keyboard's choice of a block or a bridge
    // -----------------------------------------------------------------

    /// Selects the block belonging to `file_id` on the active Parts picture
    /// (whether in normal or by-feature view), clearing transient overlays so
    /// the jumped-to file is focused cleanly on the 3D map.
    pub fn select_file(&mut self, file_id: &str) -> bool {
        let Some(picture) = self.picture.as_ref().map(|(_, picture)| picture.clone()) else {
            return false;
        };
        let (scene, words) = match picture.features.as_ref() {
            Some(features) if self.shows_by_feature() => (&features.scene, &features.words),
            _ => (&picture.scene, &picture.words),
        };
        let found = words.file_ids.iter().enumerate().find_map(|(g, slabs)| {
            slabs.iter().enumerate().find_map(|(s, id)| {
                if id != file_id {
                    return None;
                }
                let slab = scene.grounds.get(g)?.slabs.get(s)?;
                if slab.blocks.is_empty() {
                    return None;
                }
                let b = slab
                    .blocks
                    .iter()
                    .position(|block| block.node == slab.file)
                    .unwrap_or(0);
                Some(BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                })
            })
        });
        let Some(block) = found else {
            return false;
        };
        self.follow = None;
        self.tour = false;
        self.found = None;
        self.block_code = None;
        if self.shows_by_feature() {
            if let Some(features) = picture.features.as_ref() {
                self.edit
                    .select_block(&features.scene, &features.said, block);
            }
            self.selected = None;
        } else {
            self.selected = Some(Target::Block(block));
        }
        true
    }

    /// The arrow keys: `dx` along a slab, `dy` from slab to slab, the
    /// slabs of the web app first, then those across the gap. With
    /// nothing chosen, the block where the web app starts is chosen.
    pub fn select_step(&mut self, dx: isize, dy: isize) -> bool {
        let Some((_, picture)) = self.picture.as_ref() else {
            return false;
        };
        let scene = &picture.scene;
        let slabs: Vec<SlabRef> = scene
            .grounds
            .iter()
            .enumerate()
            .flat_map(|(g, ground)| {
                (0..ground.slabs.len()).map(move |s| SlabRef { ground: g, slab: s })
            })
            .filter(|at| !scene.slab(*at).blocks.is_empty())
            .collect();
        if slabs.is_empty() {
            return false;
        }
        let first = || {
            picture
                .words
                .start
                .as_ref()
                .map(|spot| spot.block)
                .unwrap_or(BlockRef {
                    ground: slabs[0].ground,
                    slab: slabs[0].slab,
                    block: 0,
                })
        };
        let now = match self.selected {
            Some(Target::Block(at)) => at,
            _ => {
                self.selected = Some(Target::Block(first()));
                return true;
            }
        };
        let blocks = |at: SlabRef| scene.slab(at).blocks.len() as isize;
        let here = SlabRef {
            ground: now.ground,
            slab: now.slab,
        };
        let next = if dy != 0 {
            let place = slabs.iter().position(|at| *at == here).unwrap_or(0) as isize;
            let goal = (place + dy).clamp(0, slabs.len() as isize - 1) as usize;
            let slab = slabs[goal];
            BlockRef {
                ground: slab.ground,
                slab: slab.slab,
                block: (now.block as isize).clamp(0, blocks(slab) - 1) as usize,
            }
        } else {
            BlockRef {
                block: (now.block as isize + dx).clamp(0, blocks(here) - 1) as usize,
                ..now
            }
        };
        self.selected = Some(Target::Block(next));
        true
    }

    /// Tab: the next bridge (`back`: the one before).
    pub fn select_bridge(&mut self, back: bool) -> bool {
        let Some((_, picture)) = self.picture.as_ref() else {
            return false;
        };
        let count = picture.scene.bridges.len();
        if count == 0 {
            return false;
        }
        let next = match (self.selected, back) {
            (Some(Target::Bridge(b)), false) => (b + 1) % count,
            (Some(Target::Bridge(b)), true) => (b + count - 1) % count,
            (_, false) => 0,
            (_, true) => count - 1,
        };
        self.selected = Some(Target::Bridge(next));
        true
    }

    /// Way 1 offers the agent, or starts it (`run.step`), on the exact
    /// picture; an update or continue run keeps the picture by feature on
    /// screen.
    pub fn begin_explain(&mut self, run: ExplainRun) {
        let keep_features = run.is_update() || run.is_continue();
        self.follow = None;
        self.lesson = None;
        self.change = None;
        self.file_lesson = None;
        self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
        self.lesson_run = None;
        self.tour = false;
        self.found = None;
        self.selected = None;
        self.pointed = None;
        self.edit = Default::default();
        self.block_code = None;
        self.tray_left = None;
        self.tray_grab = None;
        self.lights_on = false;
        self.lights_since = None;
        self.walk_explain = WalkExplain::default();
        self.just_saved = false;
        self.by_feature = keep_features.then_some(true);
        self.explain = Some(run);
    }

    /// The offer or the failed run goes away: the exact picture with its
    /// usual keys. A run that works is stopped first (`stop_explain`).
    pub fn end_explain(&mut self) -> bool {
        if self
            .explain
            .as_ref()
            .is_some_and(|run| run.step == Step::Running)
        {
            return false;
        }
        self.explain.take().is_some()
    }

    /// Offers or starts an agent run to explain one file's lesson, keeping
    /// the current picture and open code tray in place. `false` when a
    /// project explain run is already active.
    pub fn begin_lesson_explain(&mut self, run: ExplainRun) -> bool {
        if self.explain.is_some() {
            return false;
        }
        self.lesson_run = Some(run);
        true
    }

    /// Dismisses a file-lesson offer or failed run without closing the code
    /// tray. A running job is stopped first.
    pub fn end_lesson_explain(&mut self) -> bool {
        if self
            .lesson_run
            .as_ref()
            .is_some_and(|run| run.step == Step::Running)
        {
            return false;
        }
        self.lesson_run.take().is_some()
    }

    /// Clears a file-lesson offer or failed run when switching blocks or
    /// leaving the code tray, while leaving an in-flight run alone.
    fn dismiss_idle_lesson_run(&mut self) {
        if self
            .lesson_run
            .as_ref()
            .is_some_and(|run| run.step != Step::Running)
        {
            self.lesson_run = None;
        }
    }

    /// Reads the run's news. When features or a way were stored, the
    /// picture is read again from the map of `index`'s project; when the
    /// run ended with features, board B3 shows with the lead feature.
    pub fn poll_explain(&mut self, index: &GraphIndex, project: &str) -> Polled {
        let Some(run) = self.explain.as_mut() else {
            return Polled::default();
        };
        let polled = run.poll();
        let root = run.root.clone();
        let db = run.db.clone();
        let is_update = run.is_update();
        let is_continue = run.is_continue();
        let saves_progress = run.saves_progress();
        let overhead = agent_overhead(Some(&run.agent));
        if !polled.gone.is_empty() {
            self.acknowledged_gone.extend(polled.gone.iter().cloned());
        }
        if polled.stored || matches!(polled.ended, Some(Ended::Features)) {
            let db = db.unwrap_or_else(|| Store::default_path(&root));
            if let Ok(store) = Store::open(&db) {
                if let Some(picture) = PartsPicture::from_store(index, &store, project, &root) {
                    let out = picture.features.as_ref().and_then(|features| {
                        out_of_date_from_store(
                            index,
                            &store,
                            &root,
                            &features.said.explained,
                            overhead,
                        )
                    });
                    let had = self.picture.is_some();
                    let has = picture.features.is_some();
                    self.picture = Some((root.clone(), Rc::new(picture)));
                    self.apply_out_of_date(out, false);
                    if !had {
                        self.shown_since.set(None);
                    }
                    // A walk keeps going; its way is read again.
                    if self.follow.is_none() && has {
                        self.by_feature = Some(true);
                    }
                }
            }
        }
        match &polled.ended {
            Some(Ended::Features) => {
                self.explain = None;
                let foreign = self.picture.as_ref().is_some_and(|(_, p)| p.foreign);
                self.just_saved =
                    saves_progress && !foreign && self.stopped_missing_ways().is_empty();
                if self.follow.is_none() {
                    let was_by_feature = self.shows_by_feature();
                    self.show_by_feature();
                    if was_by_feature || is_update || is_continue {
                        self.entered_by_feature = false;
                    }
                }
            }
            Some(Ended::Stopped) => {
                self.explain = None;
                self.just_saved = false;
                self.by_feature = if is_update || is_continue || self.by_feature_only() {
                    Some(true)
                } else {
                    None
                };
            }
            Some(Ended::Failed) => {
                self.just_saved = false;
            }
            Some(Ended::Lesson(_)) | Some(Ended::Change(_)) | None => {}
        }
        polled
    }

    /// Reads a file-lesson run's news. When the lesson is stored, updates
    /// `file_lesson` (if that file's tray is open) and starts walking the
    /// lesson automatically.
    pub fn poll_lesson(&mut self, index: &GraphIndex) -> Polled {
        let Some(run) = self.lesson_run.as_mut() else {
            return Polled::default();
        };
        let polled = run.poll();
        match &polled.ended {
            Some(Ended::Lesson(lesson)) => {
                self.lesson_run = None;
                if self.open_block_path() == Some(lesson.path.as_str()) {
                    self.lesson_lookup_seq = self.lesson_lookup_seq.wrapping_add(1);
                    self.file_lesson = Some(FileLesson::Ready {
                        path: lesson.path.clone(),
                        lesson: Some(lesson.clone()),
                    });
                }
                self.start_lesson_with(index, lesson.clone());
            }
            Some(Ended::Stopped) => {
                self.lesson_run = None;
            }
            Some(Ended::Failed) | Some(Ended::Features) | Some(Ended::Change(_)) | None => {}
        }
        polled
    }

    /// What a key does while the agent is offered, at work or failed.
    /// `None` when there is no run, or the key is for the picture (`R`
    /// turns it, a walk of a done feature keeps its keys, and an open code
    /// tray keeps its scroll keys during a file-lesson run).
    pub fn explain_key(&self, key: &str) -> Option<FeatureKey> {
        let run = self.explain.as_ref().or(self.lesson_run.as_ref())?;
        if self.follow.is_some() || key == "r" {
            return None;
        }
        if self.explain.is_none()
            && self.lesson_run.is_some()
            && self.block_code_at().is_some()
            && matches!(
                key,
                "up" | "down" | "pageup" | "pagedown" | "space" | "home" | "end"
            )
        {
            return None;
        }
        Some(match (&run.step, key) {
            (Step::Offer, "enter") => FeatureKey::Press(ActionKey::Explain),
            (Step::Offer, "escape") => FeatureKey::Press(ActionKey::NotNow),
            (Step::Offer, "a") => FeatureKey::Press(ActionKey::OtherAgent),
            (Step::Running, "escape") => FeatureKey::Press(ActionKey::Stop),
            (Step::Failed(_), "enter") => FeatureKey::Press(ActionKey::TryAgain),
            (Step::Failed(_), "escape") => FeatureKey::Press(ActionKey::ShowExact),
            _ => FeatureKey::Nothing,
        })
    }

    /// What is chosen now, for the painter: it holds no borrow, so it can
    /// go into the paint step.
    pub fn mode_now(&self) -> ModeNow {
        // The light first: it says whether anything still moves.
        let glass = self.glass_now();
        // The feature the pointer is on, or traveling to the buttons of.
        let on = self.hover_active();
        let (hover_feature, hover_morph) = self.morph_now(on);
        let has_tab_focus = self.tab_focus.is_some();
        ModeNow {
            offer_back: !has_tab_focus && self.offers_again(),
            run: (!has_tab_focus)
                .then(|| {
                    self.explain
                        .as_ref()
                        .or(self.lesson_run.as_ref())
                        .map(ExplainRun::now)
                        .or_else(|| self.active_out_of_date().cloned().map(RunNow::out_of_date))
                })
                .flatten(),
            selected: self
                .selected
                .filter(|t| !has_tab_focus || matches!(t, Target::Screen(_))),
            by_feature: self.by_feature,
            follow: (!has_tab_focus)
                .then(|| {
                    self.follow.map(|follow| {
                        (
                            follow.way,
                            follow.stop,
                            crate::clock::since(follow.step_at).as_secs_f32(),
                            follow.came_from,
                        )
                    })
                })
                .flatten(),
            follow_scroll: if has_tab_focus {
                0
            } else {
                self.follow.map_or(0, |follow| follow.scroll)
            },
            hide_walk_tray: !has_tab_focus && self.hide_walk_tray,
            lesson_way: (!has_tab_focus)
                .then(|| self.lesson.as_ref().map(|walk| walk.way.clone()))
                .flatten(),
            change_way: (!has_tab_focus).then(|| self.change.clone()).flatten(),
            file_key: (!has_tab_focus).then(|| self.file_key()).flatten(),
            walk_changed: (!has_tab_focus)
                .then(|| self.follow.and_then(|follow| follow.changed))
                .flatten(),
            reframe: self.reframe_share(),
            next_request: !has_tab_focus && self.next_request().is_some(),
            prev_request: !has_tab_focus && self.prev_request().is_some(),
            in_sequence: !has_tab_focus
                && self.follow.is_some_and(|follow| {
                    matches!(follow.way, WayAt::Request(_))
                        && (self.tour
                            || self
                                .picture
                                .as_ref()
                                .is_some_and(|(_, p)| p.commands.is_some()))
                }),
            found: (!has_tab_focus).then(|| self.found.clone()).flatten(),
            walk_view: (!has_tab_focus)
                .then(|| match (self.follow, self.walk_left) {
                    (Some(follow), _) if matches!(follow.way, WayAt::Feature(_)) => Some((
                        follow.way,
                        follow.stop,
                        ease_out_cubic(self.walk_share(follow.began)),
                    )),
                    (None, Some((at, stop, left))) => {
                        let share = 1.0 - self.walk_share(left);
                        (share > 0.0).then(|| (at, stop, ease_out_cubic(share)))
                    }
                    _ => None,
                })
                .flatten(),
            edit: (!has_tab_focus)
                .then(|| Some(self.edit.clone()).filter(|edit| edit.selected.is_some()))
                .flatten(),
            hiding: self.hide_share(),
            hid: self
                .hid
                .as_ref()
                .map(|(_, name)| name.clone())
                .filter(|_| self.shows_by_feature()),
            closing: self.close_share(),
            lift_times: self.lift_times(),
            held: (self.edit.carrying() || self.lift_times().1.is_some())
                .then(|| {
                    self.carry_pictures
                        .iter()
                        .map(|(_, picture)| picture.clone())
                        .collect::<Vec<_>>()
                })
                .filter(|pictures| !pictures.is_empty()),
            carrying: self.edit.carrying(),
            buttons: self
                .buttons
                .beats(self.now_ms(), crate::platform::reduce_motion_enabled()),
            items: self
                .items
                .beats(self.now_ms(), crate::platform::reduce_motion_enabled()),
            transition: self.transition_share(crate::platform::reduce_motion_enabled()),
            walkless_grounds: self
                .features()
                .map(|f| {
                    f.scene
                        .grounds
                        .iter()
                        .enumerate()
                        .filter_map(|(g, ground)| {
                            let feature = ground.feature?;
                            (!self.feature_has_walk(feature)).then_some(g)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            hover_feature,
            hover_morph,
            pointed_inert: self
                .pointed
                .is_some_and(|target| inert_kind(target) && !self.click_answers(target)),
            glass,
            fresh_asked: self.fresh_asked,
            lights_on: self.lights_on,
            lights_since: self
                .lights_since
                .filter(|_| self.shows_lights())
                .map(|since| crate::clock::since(since).as_secs_f32()),
            lights: self.lights.clone(),
            walk_explain: self
                .at_feature_last_stop()
                .then(|| self.walk_explain.clone()),
            pending_screen: self.pending_screen.clone(),
            candidate_picker: self.candidate_picker.clone(),
            screen_warning: self.screen_warning.clone(),
            stopped_missing: self.stopped_missing_ways().len(),
            can_continue: !has_tab_focus && self.can_continue(),
            just_saved: !has_tab_focus && self.just_saved,
            tab_focus: self.tab_focus.clone(),
            walk_warning_expanded: !has_tab_focus && self.walk_warning_expanded(),
            note_sides: self.memo.borrow().note_sides,
            orbiting: self.drag.is_some(),
            screen_anchors: self.memo.borrow().screen_anchors(),
            tray: if has_tab_focus {
                (None, None)
            } else {
                (
                    self.follow
                        .map(|follow| crate::clock::since(follow.began).as_secs_f32()),
                    self.tray_left
                        .filter(|_| self.follow.is_none())
                        .map(|(at, stop, when)| (at, stop, crate::clock::since(when).as_secs_f32()))
                        .filter(|(_, _, since)| *since < 1.0),
                )
            },
            block_code: if has_tab_focus {
                None
            } else {
                self.block_code
                    .as_ref()
                    .map(|(code, scroll, when, closing)| {
                        (
                            code.clone(),
                            *scroll,
                            crate::clock::since(*when).as_secs_f32(),
                            *closing,
                        )
                    })
                    .filter(|(_, _, since, closing)| !closing || *since < 1.0)
            },
        }
    }

    /// The light and the parallax now: the pointer's place trails the
    /// pointer over about 120 ms and the parallax over 200 ms. With
    /// Motion: Less the light stays at rest and nothing moves.
    pub fn glass_now(&self) -> Glass {
        let reduce = crate::platform::reduce_motion_enabled();
        let mut st = self.glass_state.borrow_mut();
        let now = self.now_ms();
        let dt = st
            .last
            .map_or(1.0, |last| ((now - last) / 1000.0).clamp(0.0, 0.1) as f32);
        st.last = Some(now);
        let memo = self.memo.borrow();
        let origin = memo.origin.unwrap_or(point(0.0, 0.0));
        let room = memo.room.unwrap_or((1424.0, 838.0));
        let target = self
            .pointer
            .map(|p| point(f32::from(p.x) - origin.x, f32::from(p.y) - origin.y));
        let k = |tau: f32| 1.0 - (-dt / tau).exp();
        let was = st.presence;
        let want = if target.is_some() && !reduce {
            1.0
        } else {
            0.0
        };
        if let Some(t) = target {
            // The light is not carried across the picture from the last
            // place when the pointer comes back: it starts there.
            st.at = if was < 0.02 {
                t
            } else {
                point(
                    st.at.x + (t.x - st.at.x) * k(LIGHT_TRAIL_SECS),
                    st.at.y + (t.y - st.at.y) * k(LIGHT_TRAIL_SECS),
                )
            };
        }
        st.presence += (want - st.presence) * k(LIGHT_TRAIL_SECS);
        if (st.presence - want).abs() <= 0.03 {
            st.presence = want;
        }
        let aim = match target {
            Some(t) if !reduce => point(
                -((t.x - room.0 / 2.0) / (room.0 / 2.0)).clamp(-1.0, 1.0),
                -((t.y - room.1 / 2.0) / (room.1 / 2.0)).clamp(-1.0, 1.0),
            ),
            _ => point(0.0, 0.0),
        };
        st.parallax = point(
            st.parallax.x + (aim.x - st.parallax.x) * k(PARALLAX_TRAIL_SECS),
            st.parallax.y + (aim.y - st.parallax.y) * k(PARALLAX_TRAIL_SECS),
        );
        // Converge cleanly once sub-0.12px of parallax remains (avoids 100-frame tails).
        if (st.parallax.x - aim.x).abs() <= 0.03 {
            st.parallax.x = aim.x;
        }
        if (st.parallax.y - aim.y).abs() <= 0.03 {
            st.parallax.y = aim.y;
        }
        let near_glass =
            target.is_some_and(|t| self.pointer_near_glass(t)) || self.pointer_near_glass(st.at);
        if let Some(t) = target {
            if !near_glass || (t.x - st.at.x).abs() + (t.y - st.at.y).abs() <= 4.0 {
                st.at = t;
            }
        }
        let moving = !reduce
            && self.has_visible_glass()
            && ((st.presence - want).abs() > 0.03
                || (st.parallax.x - aim.x).abs() > 0.03
                || (st.parallax.y - aim.y).abs() > 0.03
                || (near_glass
                    && target
                        .is_some_and(|t| (t.x - st.at.x).abs() + (t.y - st.at.y).abs() > 4.0)));
        self.glass_moves.set(moving);
        Glass {
            at: st.at,
            presence: if reduce { 0.0 } else { st.presence },
            parallax: if reduce { point(0.0, 0.0) } else { st.parallax },
        }
    }

    /// The feature the pointer is on, on its buttons, or in the corridor
    /// between them (its name, the gap and the buttons together): it stays
    /// the hovered one for `HOVER_GRACE_MS` after the pointer left the
    /// corridor, so the buttons are still there when the pointer reaches
    /// them.
    fn hover_active(&self) -> Option<usize> {
        let g = self.hover_feature?;
        let inside = matches!(
            self.pointed,
            Some(Target::Feature(_) | Target::Key(ActionKey::Rename | ActionKey::Hide))
        ) || {
            let memo = self.memo.borrow();
            match (self.pointer, memo.origin, memo.hover_hull) {
                (Some(p), Some(origin), Some((hg, hull))) if hg == g => {
                    let (x, y) = (f32::from(p.x) - origin.x, f32::from(p.y) - origin.y);
                    x >= hull.origin.x
                        && x <= hull.origin.x + hull.size.width
                        && y >= hull.origin.y
                        && y <= hull.origin.y + hull.size.height
                }
                _ => false,
            }
        };
        if inside {
            self.hover_out.set(None);
            return Some(g);
        }
        let now = self.now_ms();
        let since = self.hover_out.get().unwrap_or_else(|| {
            self.hover_out.set(Some(now));
            now
        });
        let waiting = now - since < HOVER_GRACE_MS;
        if waiting {
            self.glass_moves.set(true);
        }
        waiting.then_some(g)
    }

    /// The feature whose buttons show beside its name now, and how far
    /// they have grown out of their drop of glass (`None`: they stand
    /// there). They grow with a spring when the pointer comes onto the
    /// name and merge back when it leaves.
    fn morph_now(&self, on: Option<usize>) -> (Option<usize>, Option<f32>) {
        if crate::platform::reduce_motion_enabled() {
            return (on, None);
        }
        let now = self.now_ms();
        let mut st = self.morph_state.borrow_mut();
        let value = |st: &MorphState| -> f32 {
            let x = ((now - st.since) as f32 / SINK_OUT_MS).max(0.0);
            if st.entering {
                if x >= 1.0 {
                    1.0
                } else {
                    // Shared spring settle: goes a little past 1 once, then settles.
                    st.from + (1.0 - st.from) * (1.0 - spring_settle(x))
                }
            } else {
                st.from * (1.0 - ease_out_cubic(x))
            }
        };
        let current = if st.feature.is_some() {
            value(&st)
        } else {
            0.0
        };
        match (on, st.feature) {
            (Some(g), feature) if feature != Some(g) || !st.entering => {
                st.from = if feature == Some(g) { current } else { 0.0 };
                st.feature = Some(g);
                st.entering = true;
                st.since = now;
            }
            (None, Some(_)) if st.entering => {
                st.from = current;
                st.entering = false;
                st.since = now;
            }
            _ => {}
        }
        let current = if st.feature.is_some() {
            value(&st)
        } else {
            0.0
        };
        let settled_in = st.entering && (now - st.since) as f32 >= SINK_OUT_MS;
        let settled_out = !st.entering && (now - st.since) as f32 >= SINK_OUT_MS;
        if settled_out {
            st.feature = None;
        }
        let animating = st.feature.is_some() && !settled_in;
        self.glass_moves.set(self.glass_moves.get() || animating);
        (st.feature, animating.then_some(current))
    }

    /// The tracker's clock, in milliseconds.
    fn now_ms(&self) -> Ms {
        self.frozen_ms
            .get()
            .unwrap_or_else(|| crate::clock::since(self.clock).as_secs_f64() * 1000.0)
    }

    /// For a test: the state's clock (the buttons' timing, the light, the
    /// hover grace and the morph) stands still where it is, and moves only
    /// by `advance_clock`, so what a test sees does not depend on how fast
    /// the machine is.
    #[cfg(test)]
    pub fn freeze_clock(&self) {
        self.frozen_ms.set(Some(self.now_ms()));
    }

    /// For a test: moves the frozen clock on by `ms` milliseconds.
    #[cfg(test)]
    pub fn advance_clock(&self, ms: f64) {
        self.frozen_ms.set(Some(self.now_ms() + ms));
    }

    /// The action whose button is at this place of the window.
    fn button_at(&self, position: Point<Pixels>) -> Option<ActionKey> {
        match self.target_at(position) {
            Some(Target::Key(key)) => Some(key),
            _ => None,
        }
    }

    /// `false` for an action whose button was dim in the last frame.
    pub fn can_press(&self, key: ActionKey) -> bool {
        !self.memo.borrow().cannot.contains(&key)
    }

    /// An action could not be done: its button shakes and dims.
    pub fn button_cannot(&mut self, key: ActionKey) {
        let now = self.now_ms();
        self.buttons.cannot_do(key, now);
    }

    /// A canvas item (such as a walkless feature name or dead bridge) could
    /// not answer its click: it shakes and dims with the shared cannot curve.
    pub fn item_cannot(&mut self, target: Target) {
        let now = self.now_ms();
        self.items.cannot_do(target, now);
    }

    /// The current hover/press/cannot beat for a canvas item, for tests.
    #[cfg(test)]
    pub fn item_beat(&self, target: Target) -> ItemBeat {
        self.items.beat(
            target,
            self.now_ms(),
            crate::platform::reduce_motion_enabled(),
        )
    }

    /// `true` while the pointer is on something a click does something
    /// to: a button, or a block, bridge or feature's name that answers a
    /// click. It shows a pointing hand.
    pub fn over_button(&self) -> bool {
        if self
            .pointed
            .is_some_and(|target| self.click_answers(target))
        {
            return true;
        }
        self.edit.carrying()
            && self
                .pointer
                .and_then(|pos| self.carry_ground_at(pos))
                .is_some_and(|g| {
                    self.feature_key_of_ground(g)
                        .is_some_and(|key| self.edit.carry.as_deref() != Some(key.as_str()))
                })
    }

    /// While carrying a lifted block, returns the feature ground under
    /// `position` (whether on its name, its ground, its slab, or any of its
    /// blocks). Returns `None` when pointing at a button so `Put it here` /
    /// `Put it back` never lose focus.
    pub fn carry_ground_at(&self, position: Point<Pixels>) -> Option<usize> {
        if !self.shows_by_feature() || self.follow.is_some() || !self.edit.carrying() {
            return None;
        }
        match self.target_at(position) {
            Some(Target::Key(_)) => return None,
            Some(Target::Feature(g)) => return Some(g),
            Some(Target::Block(block)) => return Some(block.ground),
            _ => {}
        }
        let memo = self.memo.borrow();
        let origin = memo.origin?;
        let at = point(
            f32::from(position.x) - origin.x,
            f32::from(position.y) - origin.y,
        );
        let (_, picture) = self.picture.as_ref()?;
        let features = picture.features.as_ref()?;
        match memo.view?.item_at(&features.scene, at)? {
            und_core::layout_parts::PartsItem::Block(block) => Some(block.ground),
            und_core::layout_parts::PartsItem::Slab(slab) => Some(slab.ground),
            und_core::layout_parts::PartsItem::Ground(g) => Some(g),
            _ => None,
        }
    }

    /// Whether a click on `target` does something now, as
    /// `parts_released` would: a button presses; a feature's name walks
    /// its feature; a block opens its code (on the found places, only a
    /// found one is chosen); a bridge follows its request. A word only
    /// lights the thing it names.
    pub fn click_answers(&self, target: Target) -> bool {
        if let Some(focus) = self.tab_focus.as_deref() {
            if matches!(target, Target::Screen(_)) {
                return true;
            }
            return match (focus, target) {
                (
                    TabFocus::Quiz(quiz) | TabFocus::CatchUp(CatchUpFocus::Question(quiz)),
                    Target::QuizChoice(_),
                ) => !quiz.answered,
                (
                    TabFocus::Quiz(quiz) | TabFocus::CatchUp(CatchUpFocus::Question(quiz)),
                    Target::Block(block),
                ) => {
                    !quiz.answered
                        && quiz.choices.iter().any(|c| match c.target {
                            FocusTarget::Block(b) => b == block,
                            FocusTarget::Slab(s) => {
                                s.ground == block.ground && s.slab == block.slab
                            }
                            FocusTarget::Ground(_) => false,
                        })
                }
                (TabFocus::Changes(changes), Target::Block(block)) => {
                    changes.marks.iter().any(|m| match m.target {
                        FocusTarget::Block(b) => b.ground == block.ground && b.slab == block.slab,
                        FocusTarget::Slab(s) => s.ground == block.ground && s.slab == block.slab,
                        FocusTarget::Ground(g) => g == block.ground,
                    })
                }
                (TabFocus::Story(_), Target::Block(_) | Target::Feature(_)) => true,
                _ => false,
            };
        }
        if self.explain.is_some() {
            return matches!(target, Target::Key(_));
        }
        if self.candidate_picker.is_some() {
            return matches!(target, Target::Key(_) | Target::ScreenCandidate(_));
        }
        if let Some(pending) = &self.pending_screen {
            return match target {
                Target::Key(_) => true,
                Target::Block(block) => pending.candidates.iter().any(|c| c.block == block),
                _ => false,
            };
        }
        let by_feature = self.shows_by_feature() && self.follow.is_none();
        if self.shows_lights() {
            return matches!(target, Target::Key(_) | Target::Feature(_));
        }
        if by_feature && self.edit.carrying() {
            return match target {
                Target::Key(_) => true,
                Target::Feature(g) | Target::Block(BlockRef { ground: g, .. }) => self
                    .feature_key_of_ground(g)
                    .is_some_and(|key| self.edit.carry.as_deref() != Some(key.as_str())),
                _ => false,
            };
        }
        match target {
            Target::Key(_)
            | Target::Screen(_)
            | Target::QuizChoice(_)
            | Target::WalkExplainInput
            | Target::WalkWarningPill
            | Target::TrayOpenFile => true,
            Target::Word(_) | Target::ScreenCandidate(_) => false,
            Target::Feature(_) => by_feature,
            Target::Bridge(bridge) => self
                .picture
                .as_ref()
                .is_some_and(|(_, picture)| picture.ways.get(bridge).is_some_and(Option::is_some)),
            Target::Block(_) if by_feature => true,
            Target::Block(block) => match self.found.as_ref() {
                Some(found) => found
                    .places
                    .iter()
                    .any(|place| place.on == StopOn::Block(block)),
                None => self.block_code_at() != Some(block),
            },
        }
    }

    /// How far a glide that began at `began` has come, 0 to 1, before
    /// easing.
    fn walk_share(&self, began: Instant) -> f32 {
        (crate::clock::since(began).as_secs_f32() * 1000.0 / CAMERA_GLIDE_MS as f32).clamp(0.0, 1.0)
    }

    fn glide_running(&self) -> bool {
        self.glide.is_some_and(|(_, began)| {
            crate::clock::since(began) < Duration::from_millis(CAMERA_GLIDE_MS)
        })
    }

    /// The camera as it is now, during a glide too.
    pub fn camera_now(&self) -> StackCamera {
        let to = self.camera;
        let Some((from, began)) = self.glide.filter(|_| self.glide_running()) else {
            return to;
        };
        let part = crate::clock::since(began).as_secs_f32() * 1000.0 / CAMERA_GLIDE_MS as f32;
        let t = ease_out_cubic(part.clamp(0.0, 1.0));
        StackCamera {
            turn: lerp(from.turn, to.turn, t),
            tilt: lerp(from.tilt, to.tilt, t),
            zoom: lerp(from.zoom, to.zoom, t),
            pan_x: lerp(from.pan_x, to.pan_x, t),
            pan_y: lerp(from.pan_y, to.pan_y, t),
        }
    }

    fn move_camera(&mut self, target: StackCamera, glides: bool) {
        let mut from = self.camera_now();
        // Turn the short way round, also after many turns by hand.
        from.turn = target.turn + (from.turn - target.turn + 180.0).rem_euclid(360.0) - 180.0;
        self.camera = target;
        self.glide = glides.then(|| (from, crate::clock::now()));
    }

    /// The turn key: a quarter turn.
    pub fn turn_by(&mut self, degrees: f32, glides: bool) {
        let mut camera = self.camera_now();
        camera.turn += degrees;
        self.move_camera(camera, glides);
    }

    /// The scroll wheel moves the picture. It follows the hand: no glide.
    /// Clamped proportionally to viewport size and zoom so the 3D scene stays
    /// reachable and never slides completely off-screen behind bottom panels.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        let mut camera = self.camera_now();
        let (rw, rh) = self.memo.borrow().room.unwrap_or((1200.0, 720.0));
        let max_x = (rw * 0.42 * camera.zoom).clamp(160.0, 2400.0);
        let max_y = (rh * 0.36 * camera.zoom).clamp(120.0, 2400.0);
        camera.pan_x = (camera.pan_x + dx).clamp(-max_x, max_x);
        camera.pan_y = (camera.pan_y + dy).clamp(-max_y, max_y);
        self.move_camera(camera, false);
    }

    /// Zooms by a share: 0.15 is 15% nearer.
    pub fn zoom_by(&mut self, step: f32, glides: bool) {
        let mut camera = self.camera;
        camera.zoom = (camera.zoom * (1.0 + step)).clamp(0.5, 6.0);
        self.move_camera(camera, glides);
    }

    /// Back to the first view.
    pub fn fit(&mut self, glides: bool) {
        self.move_camera(FIRST_CAMERA, glides);
    }

    /// What is at this place of the window in the last painted frame.
    pub fn target_at(&self, position: Point<Pixels>) -> Option<Target> {
        let memo = self.memo.borrow();
        let origin = memo.origin?;
        let at = point(
            f32::from(position.x) - origin.x,
            f32::from(position.y) - origin.y,
        );
        let contains = |hit: &&Hit| {
            at.x >= hit.area.origin.x
                && at.x < hit.area.origin.x + hit.area.size.width
                && at.y >= hit.area.origin.y
                && at.y < hit.area.origin.y + hit.area.size.height
        };
        if let Some(hit) = memo.hits.iter().find(contains) {
            return Some(hit.target);
        }
        let (_, picture) = self.picture.as_ref()?;
        // The scene that is drawn: the picture by feature's while it shows.
        let scene = match picture.features.as_ref() {
            Some(features) if self.by_feature == Some(true) => &features.scene,
            _ => &picture.scene,
        };
        match memo.view?.item_at(scene, at)? {
            und_core::layout_parts::PartsItem::Block(block) => Some(Target::Block(block)),
            und_core::layout_parts::PartsItem::Bridge(bridge) => Some(Target::Bridge(bridge)),
            _ => None,
        }
    }

    /// The scroll bar of the code in the tray (a block's code or a long
    /// lesson stop), if the code is longer than the tray: where the picture
    /// starts on the window, the bar's track and what the code shows.
    fn tray_bar(&self) -> Option<(Pt, Bounds<f32>, crate::canvas::parts_tray::ScrollView)> {
        use crate::canvas::parts_tray as tray;
        let memo = self.memo.borrow();
        let (origin, bounds) = (memo.origin?, memo.tray?);
        let room = memo.room.unwrap_or((1424.0, 838.0));
        let rows = tray::block_rows(room);
        if let Some((code, scroll, _, closing)) = self.block_code.as_ref() {
            if *closing || code.code.len() <= rows {
                return None;
            }
            let well = memo
                .tray_well
                .unwrap_or_else(|| tray::places(bounds, tray::NO_BUTTONS).well);
            let track = tray::bar_track(well, rows.max(tray::LEAST_ROWS));
            let view = tray::ScrollView {
                total: code.code.len(),
                shown: rows,
                at: (*scroll).min(code.code.len() - rows),
            };
            return Some((origin, track, view));
        }
        let follow = self.follow?;
        let way = self.way()?;
        let stop = way.stops.get(follow.stop)?;
        if !tray::is_part_stop(way, stop) {
            return None;
        }
        let total = tray::part_stop_line_count(way, stop);
        if total <= rows {
            return None;
        }
        let well = memo.tray_well?;
        let track = tray::bar_track(well, rows.max(tray::LEAST_ROWS));
        let view = tray::ScrollView {
            total,
            shown: rows,
            at: follow.scroll.min(total - rows),
        };
        Some((origin, track, view))
    }

    /// The bar, where `position` is on it, with the height on it in the
    /// tray's own coordinates.
    fn tray_bar_at(
        &self,
        position: Point<Pixels>,
    ) -> Option<(Bounds<f32>, crate::canvas::parts_tray::ScrollView, f32)> {
        let (origin, track, view) = self.tray_bar()?;
        let y = f32::from(position.y) - origin.y;
        let x = f32::from(position.x) - origin.x;
        // A wider place than the bar itself, so it is easy to take.
        let on = x >= track.origin.x - 8.0
            && x <= track.origin.x + track.size.width + 8.0
            && y >= track.origin.y
            && y <= track.origin.y + track.size.height;
        on.then_some((track, view, y))
    }

    /// Where the thumb of the tray's scroll bar is on the window, its
    /// middle and the bottom end of its track, for the tests.
    #[cfg(test)]
    pub fn tray_thumb_for_tests(&self) -> Option<(Point<Pixels>, f32)> {
        let (origin, track, view) = self.tray_bar()?;
        let thumb = crate::canvas::parts_tray::bar_thumb(track, view);
        Some((
            gpui::point(
                gpui::px(origin.x + thumb.origin.x + thumb.size.width / 2.0),
                gpui::px(origin.y + thumb.origin.y + thumb.size.height / 2.0),
            ),
            origin.y + track.origin.y + track.size.height,
        ))
    }

    /// Scrolls the code in the tray so that its first row is `row`.
    fn set_block_code_scroll(&mut self, row: usize) -> bool {
        let room = self.memo.borrow().room.unwrap_or((1424.0, 838.0));
        let Some((code, scroll, _, false)) = &mut self.block_code else {
            return false;
        };
        let most = crate::canvas::parts_tray::block_scroll_most(code, room);
        let next = row.min(most);
        let moved = next != *scroll;
        *scroll = next;
        moved
    }

    pub fn press_at(&mut self, position: Point<Pixels>) {
        // On the scroll bar of the code in the tray: the thumb is taken
        // where it is, or jumps to the place pressed.
        if let Some((track, view, y)) = self.tray_bar_at(position) {
            let thumb = crate::canvas::parts_tray::bar_thumb(track, view);
            let grab = if y >= thumb.origin.y && y <= thumb.origin.y + thumb.size.height {
                y - thumb.origin.y
            } else {
                thumb.size.height / 2.0
            };
            self.tray_grab = Some(grab);
            self.drag = None;
            self.pressed_on = None;
            let row = crate::canvas::parts_tray::row_at_thumb_top(track, view, y - grab);
            if !self.set_block_code_scroll(row) {
                self.set_follow_scroll(row);
            }
            return;
        }
        self.drag = Some((position, position, false));
        self.pressed_on = self.target_at(position);
        // A button goes down under the mouse button; one that cannot do
        // its action does not sink (a click on it shakes it).
        let (over, now) = (self.button_at(position), self.now_ms());
        let cannot = self.memo.borrow().cannot.clone();
        self.buttons
            .mouse_down(over, now, |key| !cannot.contains(&key));
        // Non-button clickable items (blocks, bridges, feature names,
        // screenshots) also press down using the same shared tracker.
        let item_over = self
            .pressed_on
            .filter(|t| !matches!(t, Target::Key(_)) && self.click_answers(*t));
        self.items.mouse_down(item_over, now, |_| true);
    }

    /// Re-checks what lies under the stationary pointer against the latest
    /// frame's hit boxes, so cursor and hover state stay accurate after clicks
    /// or layout transitions without waiting for a mouse move.
    pub fn sync_pointer_hover(&mut self) {
        if self.tray_grab.is_some() || self.drag.is_some_and(|(_, _, moved)| moved) {
            return;
        }
        let Some(position) = self.pointer else {
            return;
        };
        let under = self.target_at(position);
        if under != self.pointed {
            self.pointed = under;
            let over = match under {
                Some(Target::Key(key)) => Some(key),
                _ => None,
            };
            let now = self.now_ms();
            let rm = crate::platform::reduce_motion_enabled();
            self.buttons.pointer_moved(over, now, rm);
        }
    }

    /// The mouse moved. With the button down it turns and tilts the
    /// picture, without it the thing under the pointer lights up.
    /// `true` when the picture changed.
    pub fn pointer_moved(&mut self, position: Point<Pixels>, pressed: bool) -> bool {
        self.pointer = Some(position);
        // The thumb of the tray's scroll bar follows the hand.
        if let (Some(grab), true) = (self.tray_grab, pressed) {
            let Some((origin, track, view)) = self.tray_bar() else {
                return false;
            };
            let y = f32::from(position.y) - origin.y;
            let row = crate::canvas::parts_tray::row_at_thumb_top(track, view, y - grab);
            return self.set_block_code_scroll(row) || self.set_follow_scroll(row);
        }
        if !pressed {
            self.tray_grab = None;
            self.drag = None;
            let under = self.target_at(position);
            let changed = under != self.pointed;
            self.pointed = under;
            // On a name or on its buttons the feature is the hovered one;
            // anywhere else it stays until the pointer has been out of its
            // corridor for `HOVER_GRACE` (`hover_active`).
            if let Some(Target::Feature(g)) = under {
                self.hover_feature = Some(g);
            }
            if matches!(
                under,
                Some(Target::Feature(_) | Target::Key(ActionKey::Rename | ActionKey::Hide))
            ) {
                self.hover_out.set(None);
            }
            let over = match under {
                Some(Target::Key(key)) => Some(key),
                _ => None,
            };
            let now = self.now_ms();
            let rm = crate::platform::reduce_motion_enabled();
            // Pointing at a button or canvas item, or leaving it, starts its light.
            let lights = !self.buttons.pointer_moved(over, now, rm).is_empty();
            let item_over = under.filter(|t| {
                !matches!(t, Target::Key(_))
                    && (self.click_answers(*t) || matches!(t, Target::Word(_)))
            });
            let item_lights = !self.items.pointer_moved(item_over, now, rm).is_empty();
            // Only redraw for glass light/parallax when glass buttons or tray
            // are visible and the pointer has moved past a meaningful threshold
            // (finer near buttons within LIGHT_REACH, coarser over open sky).
            let glass_moved = if !rm && self.has_visible_glass() {
                let origin = self.memo.borrow().origin.unwrap_or(point(0.0, 0.0));
                let local = point(
                    f32::from(position.x) - origin.x,
                    f32::from(position.y) - origin.y,
                );
                let threshold = if self.pointer_near_glass(local) {
                    GLASS_POINTER_NEAR_THRESHOLD_PX
                } else {
                    GLASS_POINTER_THRESHOLD_PX
                };
                let moved_far = self.last_glass_pointer.is_none_or(|last| {
                    f32::from(position.x - last.x).abs() + f32::from(position.y - last.y).abs()
                        >= threshold
                });
                if moved_far {
                    self.last_glass_pointer = Some(position);
                }
                moved_far
            } else {
                false
            };
            if changed || lights || item_lights {
                self.last_glass_pointer = Some(position);
            }
            return changed
                || lights
                || item_lights
                || self.buttons.moving_for(now, rm)
                || self.items.moving_for(now, rm)
                || glass_moved;
        }
        let Some((from, last, moved)) = self.drag else {
            return false;
        };
        let (dx, dy) = (
            f32::from(position.x - from.x),
            f32::from(position.y - from.y),
        );
        let within_slack = if matches!(self.pressed_on, Some(Target::Key(_))) {
            dx.hypot(dy) <= BUTTON_CLICK_SLACK
        } else {
            dx.abs() + dy.abs() <= CLICK_SLACK
        };
        if !moved && within_slack {
            return false;
        }
        // The hand takes over from a move under way.
        self.items.cancel_press(self.now_ms());
        self.camera = self.camera_now();
        self.glide = None;
        self.camera.turn += f32::from(position.x - last.x) * 0.4;
        self.camera.tilt = (self.camera.tilt + f32::from(position.y - last.y) * 0.25).clamp(
            crate::canvas::stack::MIN_TILT,
            crate::canvas::stack::MAX_TILT,
        );
        self.drag = Some((from, position, true));
        self.pointed = None;
        true
    }

    /// The pointer as the frame sees it: none while the picture is
    /// dragged, so nothing lights up under the hand that turns it.
    pub fn pointer_for_frame(&self) -> Option<Point<Pixels>> {
        if self.drag.is_some_and(|(_, _, moved)| moved) {
            return None;
        }
        self.pointer
    }

    /// The pointer left the picture.
    pub fn pointer_left(&mut self) -> bool {
        self.pointer = None;
        self.last_glass_pointer = None;
        let now = self.now_ms();
        let rm = crate::platform::reduce_motion_enabled();
        self.buttons.pointer_left(now, rm);
        self.items.pointer_left(now, rm);
        self.pointed.take().is_some()
            || self.buttons.moving_for(now, rm)
            || self.items.moving_for(now, rm)
    }

    pub fn release(&mut self, position: Point<Pixels>) -> PartsClick {
        if self.tray_grab.take().is_some() {
            return PartsClick::Drag;
        }
        let (over, now) = (self.button_at(position), self.now_ms());
        self.buttons.mouse_up(over, now);
        let item_over = self
            .target_at(position)
            .filter(|t| !matches!(t, Target::Key(_)));
        self.items.mouse_up(item_over, now);
        match self.drag.take() {
            Some((_, _, false)) => PartsClick::Target(self.pressed_on.take()),
            _ => {
                self.pressed_on = None;
                PartsClick::Drag
            }
        }
    }

    /// Clears any in-flight keyboard press animation (for example when a
    /// mouse click runs a new action).
    pub fn clear_press(&mut self) {
        self.press = None;
    }

    /// A key of the action row goes down now. `false` while the same key
    /// is still going down, so a held key does not repeat its action.
    pub fn key_down(&mut self, key: ActionKey) -> bool {
        // A key held down repeats; its action runs once per stroke.
        if self
            .press
            .is_some_and(|(down, at)| down == key && crate::clock::since(at) < PRESS_DOWN)
        {
            return false;
        }
        self.press = Some((key, crate::clock::now()));
        true
    }
}

/// A small project with a web app and a FastAPI server, like board A1,
/// for tests: five functions of `src/api.ts` send requests, four routes
/// answer them, and `deleteScan` sends one that no route answers.
#[cfg(test)]
pub(crate) mod sample {
    use std::path::{Path, PathBuf};

    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use super::PartsPicture;

    pub const FILES: &[(&str, &str)] = &[
        (
            "package.json",
            "{ \"name\": \"scan-web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
        ),
        (
            "src/main.tsx",
            "import { createScan, uploadVideo } from './api';\n\n\
             export async function start(video: Blob) {\n  const id = await createScan();\n  await uploadVideo(id, video);\n}\n\n\
             start(new Blob());\n",
        ),
        (
            "src/client.ts",
            "export async function getJson(path: string) {\n  const answer = await fetch(path);\n  return answer.json();\n}\n\n\
             export async function postJson(path: string, body?: unknown) {\n  const answer = await fetch(path, { method: 'POST', body: JSON.stringify(body) });\n  return answer.json();\n}\n",
        ),
        (
            "src/api.ts",
            "import { getJson, postJson } from './client';\n\n\
             export function createScan() {\n  return postJson('/scans');\n}\n\n\
             export function uploadVideo(id: string, video: Blob) {\n  return postJson(`/scans/${id}/video`, video);\n}\n\n\
             export function getScan(id: string) {\n  return getJson(`/scans/${id}`);\n}\n\n\
             export function listScans() {\n  return getJson('/scans');\n}\n\n\
             export function deleteScan(id: string) {\n  return fetch(`/scans/${id}`, { method: 'DELETE' });\n}\n",
        ),
        (
            "backend/pyproject.toml",
            "[project]\nname = \"scan-server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
        ),
        ("backend/app/__init__.py", ""),
        (
            "backend/app/main.py",
            "from fastapi import FastAPI\n\nfrom .scans import router\n\napp = FastAPI()\napp.include_router(router)\n",
        ),
        (
            "backend/app/scans.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/scans\")\n\n\
             @router.post(\"\")\ndef create_scan():\n    return {}\n\n\
             @router.post(\"/{scan_id}/video\")\ndef upload_video(scan_id: str):\n    return {}\n\n\
             @router.get(\"/{scan_id}\")\ndef get_scan(scan_id: str):\n    return {}\n\n\
             @router.get(\"\")\ndef list_scans():\n    return []\n",
        ),
    ];

    /// The sample with a second group of requests: users, sent from their
    /// own file through the same helpers, answered by their own file.
    pub const MORE_FILES: &[(&str, &str)] = &[
        (
            "src/users.ts",
            "import { getJson, postJson } from './client';\n\n\
             export function listUsers() {\n  return getJson('/users');\n}\n\n\
             export function addUser(name: string) {\n  return postJson('/users', name);\n}\n",
        ),
        (
            "backend/app/users.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/users\")\n\n\
             @router.get(\"\")\ndef list_users():\n    return []\n\n\
             @router.post(\"\")\ndef add_user():\n    return {}\n",
        ),
    ];

    /// A web app that sends every request with `fetch` itself, from one
    /// file with many functions, to a server of two files.
    pub const FETCH_FILES: &[(&str, &str)] = &[
        (
            "package.json",
            "{ \"name\": \"notes-web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
        ),
        (
            "src/main.tsx",
            "import { loadNotes } from './notes';\n\nexport function main() {\n  loadNotes();\n}\n\nmain();\n",
        ),
        (
            "src/notes.ts",
            "export function loadNotes() {\n  return fetch('/notes');\n}\n\n\
             export function saveNote() {\n  return fetch('/notes', { method: 'POST' });\n}\n\n\
             export function loadTags() {\n  return fetch('/tags');\n}\n\n\
             export function saveTag() {\n  return fetch('/tags', { method: 'POST' });\n}\n",
        ),
        (
            "backend/pyproject.toml",
            "[project]\nname = \"notes-server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
        ),
        ("backend/app/__init__.py", ""),
        (
            "backend/app/main.py",
            "from fastapi import FastAPI\n\nfrom .notes import router as notes\nfrom .tags import router as tags\n\napp = FastAPI()\napp.include_router(notes)\napp.include_router(tags)\n",
        ),
        (
            "backend/app/notes.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/notes\")\n\n\
             @router.get(\"\")\ndef list_notes():\n    return []\n\n\
             @router.post(\"\")\ndef add_note():\n    return {}\n",
        ),
        (
            "backend/app/tags.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/tags\")\n\n\
             @router.get(\"\")\ndef list_tags():\n    return []\n\n\
             @router.post(\"\")\ndef add_tag():\n    return {}\n",
        ),
    ];

    /// Writes the project into `root`.
    pub fn write(root: &Path) {
        write_files(root, FILES);
    }

    /// Writes `files` into `root`, which is emptied first.
    pub fn write_files(root: &Path, files: &[(&str, &str)]) {
        let _ = std::fs::remove_dir_all(root);
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    /// The project written to a folder of its own and scanned, and its
    /// picture.
    pub fn picture(name: &str) -> (PathBuf, PartsPicture) {
        picture_of(name, &[FILES])
    }

    /// The picture of a project of the files of `groups`, written to a
    /// folder of its own and scanned.
    pub fn picture_of(name: &str, groups: &[&[(&str, &str)]]) -> (PathBuf, PartsPicture) {
        let (root, picture, _) = picture_and_index(name, groups);
        (root, picture)
    }

    /// The same, with the project's graph.
    pub fn picture_and_index(
        name: &str,
        groups: &[&[(&str, &str)]],
    ) -> (PathBuf, PartsPicture, GraphIndex) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("und-parts-{name}-{}-{number}", std::process::id()));
        let files: Vec<(&str, &str)> = groups
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        write_files(&root, &files);
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the sample scans");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture = PartsPicture::from_store(&index, &store, "scan-videos", &root)
            .expect("the sample fits");
        let _ = std::fs::remove_dir_all(&root);
        (root, picture, index)
    }

    /// The way of "uploading a video" an agent might write for
    /// `fixtures/webapp` (board B4), with a warning about `SCANS`.
    pub const UPLOAD_WAY: &str = r#"{
        "key": "uploading-a-video",
        "way": [
            {"at": "src/main.tsx#start", "line": 4, "text": "this is where the app starts. it asks for a new scan first"},
            {"at": "src/api.ts#createScan", "line": 6, "text": "createScan asks the server for a new scan"},
            {"at": "src/client.ts#postJson", "line": 10, "text": "postJson sends the request to the server"},
            {"at": "backend/app/api/scans.py#create_scan", "line": 12, "text": "this is where the server creates the scan. it picks the next number, saves an empty scan in SCANS and sends the number back"},
            {"at": "src/api.ts#uploadVideo", "line": 13, "text": "uploadVideo sends the video itself"},
            {"at": "backend/app/api/scans.py#upload_video", "line": 18, "text": "the server keeps the video with its scan"}
        ],
        "notes": [
            {"at": "backend/app/api/scans.py#create_scan", "line": 12, "kind": "warning",
             "text": "SCANS only lives in memory, so every scan is gone when the server restarts"}
        ]
    }"#;

    /// `fixtures/webapp` scanned in a folder of its own that stays, with
    /// nothing explained: its folder, its map and its picture.
    pub fn webapp_copy(name: &str) -> (PathBuf, std::sync::Arc<GraphIndex>, PartsPicture) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let root =
            std::env::temp_dir().join(format!("und-webapp-{name}-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_folder(&repository.join("fixtures/webapp"), &root);
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the fixture scans");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture = PartsPicture::from_store(&index, &store, "scan-videos", &root)
            .expect("the fixture fits");
        assert!(picture.features.is_none());
        (root, std::sync::Arc::new(index), picture)
    }

    pub(crate) fn copy_folder(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_folder(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// The names of the eight features of `areas("eight")`.
    pub const EIGHT: [&str; 8] = [
        "reading the settings",
        "checking the input",
        "drawing the chart",
        "saving a report",
        "sending an email",
        "keeping a log",
        "counting the visits",
        "cleaning up old files",
    ];

    /// A project with no server, scanned in a folder of its own, with a
    /// canned answer stored and the way through its lead feature:
    /// `fixtures/typescript` or `fixtures/rust` with the answers in
    /// `crates/core/tests/explain/`, or `"eight"`, a program of eight
    /// files with one feature each (the first with ten functions, so two
    /// are counted, not shown).
    pub fn areas(name: &str) -> (PathBuf, PartsPicture) {
        areas_with(name, |_| {})
    }

    /// `areas`, with `change` done to the map once the features are
    /// stored (say, a feature hidden).
    pub fn areas_with(name: &str, change: impl FnOnce(&mut Store)) -> (PathBuf, PartsPicture) {
        let (root, picture, ()) = areas_made(name, change, |_, _, _| ());
        (root, picture)
    }

    /// `areas_with`, and what `with` makes of the project's map, folder
    /// and picture before the folder is removed.
    pub fn areas_made<T>(
        name: &str,
        change: impl FnOnce(&mut Store),
        with: impl FnOnce(&GraphIndex, &Path, &PartsPicture) -> T,
    ) -> (PathBuf, PartsPicture, T) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let answers = repository.join("crates/core/tests/explain");
        let root =
            std::env::temp_dir().join(format!("und-areas-{name}-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (answer, way) = if name == "eight" {
            let mut features = Vec::new();
            for (file, feature) in EIGHT.iter().enumerate() {
                let count = match file {
                    0 => 10,
                    _ => 1 + file % 4,
                };
                let mut code = String::new();
                let mut ids = Vec::new();
                for function in 0..count {
                    let called = if function + 1 < count {
                        format!("  step{file}_{}();\n", function + 1)
                    } else {
                        String::new()
                    };
                    code.push_str(&format!(
                        "export function step{file}_{function}(): void {{\n{called}}}\n\n"
                    ));
                    ids.push(format!("\"src/part{file}.ts#step{file}_{function}\""));
                }
                let path = root.join(format!("src/part{file}.ts"));
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, code).unwrap();
                features.push(format!(
                    "{{ \"name\": \"{feature}\", \"about\": \"the program is {feature}\", \"functions\": [{}] }}",
                    ids.join(", ")
                ));
            }
            let answer = format!(
                "{{ \"summary\": \"tidy is a small program that does eight jobs\", \"features\": [{}] }}",
                features.join(", ")
            );
            (answer, None)
        } else {
            copy_folder(&repository.join("fixtures").join(name), &root);
            let read = |file: String| std::fs::read_to_string(answers.join(file)).unwrap();
            (
                read(format!("{name}-areas.json")),
                Some(read(format!("{name}-way.json"))),
            )
        };
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the project scans");
        let mut store = Store::open(&report.db_path).unwrap();
        let stored = und_core::explain::apply_features(&mut store, &answer, "Claude Code")
            .expect("the answer is stored");
        if let Some(way) = way {
            und_core::explain::apply_way(&mut store, &stored.stored[0], &way)
                .expect("the way is stored");
        }
        change(&mut store);
        let index = GraphIndex::new(store.load_graph().unwrap());
        let project = if name == "eight" { "tidy" } else { name };
        let picture = PartsPicture::by_feature_from_store(&index, &store, project, &root)
            .expect("the features are stored");
        drop(store);
        let made = with(&index, &root, &picture);
        let _ = std::fs::remove_dir_all(&root);
        (root, picture, made)
    }

    /// `fixtures/webapp` in a folder of its own, scanned, with the canned
    /// features of `good.json` and the way of "uploading a video" stored;
    /// `change` may then change its files before it is scanned again.
    pub fn explained(name: &str, change: impl FnOnce(&Path)) -> (PathBuf, PartsPicture) {
        let (root, picture, ()) = explained_with(name, change, |_, _, _| ());
        (root, picture)
    }

    /// `explained`, and what `with` makes of the scanned project's map,
    /// folder and picture before the folder is removed.
    pub fn explained_with<T>(
        name: &str,
        change: impl FnOnce(&Path),
        with: impl FnOnce(&GraphIndex, &Path, &PartsPicture) -> T,
    ) -> (PathBuf, PartsPicture, T) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let root = std::env::temp_dir().join(format!(
            "und-explained-{name}-{}-{number}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        copy_folder(&repository.join("fixtures/webapp"), &root);
        let options = ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        };
        let report = scan(&options).expect("the fixture scans");
        let mut store = Store::open(&report.db_path).unwrap();
        let answer =
            std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                .unwrap();
        und_core::explain::apply_features(&mut store, &answer, "Claude Code")
            .expect("the answer is stored");
        let report_way = und_core::explain::apply_way(&mut store, "uploading-a-video", UPLOAD_WAY)
            .expect("the way is stored");
        assert!(report_way.dropped.is_empty(), "{:?}", report_way.dropped);
        drop(store);
        change(&root);
        let report = scan(&ScanOptions {
            force: false,
            ..options
        })
        .expect("the fixture scans again");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture = PartsPicture::from_store(&index, &store, "scan-videos", &root)
            .expect("the fixture fits");
        drop(store);
        let made = with(&index, &root, &picture);
        let _ = std::fs::remove_dir_all(&root);
        (root, picture, made)
    }
}

/// The sound of a key on the picture by feature, from what it changed:
/// a block lifted, carried, put down in place; a name begun; another
/// feature or block chosen; or a list that has no more.
pub(crate) fn edit_sound(
    before: &crate::canvas::parts_edit::FeatureEdit,
    after: &crate::canvas::parts_edit::FeatureEdit,
    answer: &crate::canvas::parts_edit::Answer,
    key: crate::canvas::parts_edit::EditKey,
) {
    use crate::canvas::parts_edit::{Answer, EditKey};
    use crate::sound::{play, Moment};
    let moment = match (before.carrying(), after.carrying()) {
        (false, true) => Some(Moment::Lift),
        (true, false) if *answer == Answer::Took => Some(Moment::Land),
        (true, true) if before.carry != after.carry => Some(Moment::Carry),
        (true, _) => None,
        (false, false) if !before.typing() && after.typing() => Some(Moment::Press),
        (false, false) if before.selected != after.selected || before.block != after.block => {
            Some(Moment::Select)
        }
        (false, false) => None,
    };
    let moves = matches!(
        key,
        EditKey::Up | EditKey::Down | EditKey::Left | EditKey::Right
    );
    match moment {
        Some(moment) => play(moment),
        None if *answer == Answer::Took && moves && !after.typing() => play(Moment::Cannot),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A note to copy names the agent that explained the project, as stored
    /// with its run, not always Claude Code (issue #466). Here a fake
    /// agent named "Fake Agent" explained it, and the settings chose Codex.
    #[test]
    fn a_note_names_the_agent_that_explained_the_project() {
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let root = std::env::temp_dir().join(format!("und-note-agent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        sample::copy_folder(&repository.join("fixtures/webapp"), &root);
        let report = und_core::scan(&und_core::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the fixture scans");
        let mut store = Store::open(&report.db_path).unwrap();
        let answer =
            std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                .unwrap();
        und_core::explain::apply_features(&mut store, &answer, "Fake Agent")
            .expect("the answer is stored");
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture = PartsPicture::from_store(&index, &store, "scan-videos", &root)
            .expect("the fixture fits");
        drop(store);
        let explained_by = picture
            .features
            .as_ref()
            .map(|features| features.said.explained.agent.clone());
        let settings = crate::theme::AppSettings {
            agent: crate::theme::AgentChoice::Known("codex".into()),
            ..crate::theme::AppSettings::default()
        };
        assert_eq!(
            crate::theme::note_agent(explained_by.as_deref(), &settings),
            "Fake Agent"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sample_has_a_picture_with_four_bridges_and_a_warning() {
        let (_, picture) = sample::picture("state");
        assert_eq!(picture.scene.bridges.len(), 4);
        assert_eq!(picture.words.kinds.len(), 2);
        let start = picture
            .words
            .start
            .as_ref()
            .expect("the web app starts somewhere");
        assert_eq!(start.said(), "line 3 of src/main.tsx");
        let warning = picture.words.warning.as_ref().expect("DELETE has no route");
        assert_eq!(warning.request, "DELETE /scans/*");
    }

    #[test]
    fn b_switches_only_a_project_with_a_picture() {
        let mut state = PartsState::new();
        let root = Path::new("/project");
        state.open(root, None);
        assert!(!state.shows(root));
        assert!(!state.switch(root));
    }

    #[test]
    fn the_camera_starts_at_the_angle_of_the_board() {
        let state = PartsState::new();
        assert_eq!(state.camera_now(), FIRST_CAMERA);
    }

    #[test]
    fn a_key_held_down_does_not_repeat() {
        let mut state = PartsState::new();
        assert!(state.key_down(ActionKey::Main));
        assert!(!state.key_down(ActionKey::Main));
    }

    #[test]
    fn tab_chooses_a_bridge_and_following_it_gives_the_camera_back() {
        let (root, picture) = sample::picture("follow");
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.select_bridge(false));
        assert_eq!(state.selected, Some(Target::Bridge(0)));
        assert!(state.select_bridge(true));
        assert!(state.select_bridge(true));
        assert_eq!(
            state.selected,
            Some(Target::Bridge(2)),
            "Shift-Tab goes back"
        );

        state.turn_by(90.0, false);
        let turned = state.camera_now();
        let first = state.picture(&root).unwrap().first_way().unwrap();
        assert!(state.start_following(first));
        assert_eq!(state.selected, None);
        assert!(!state.step(-1), "nothing before the first stop");
        assert!(state.step(1));
        assert_eq!(state.follow.unwrap().stop, 1);
        state.turn_by(90.0, false);
        assert!(state.leave(false));
        assert!(state.follow.is_none());
        assert_eq!(state.camera_now(), turned, "the camera is as it was");
        assert!(!state.leave(false));
    }

    #[test]
    fn nothing_is_lit_by_pointing_while_the_picture_is_dragged() {
        let mut state = PartsState::new();
        let at = gpui::point(gpui::px(100.0), gpui::px(100.0));
        state.pointer_moved(at, false);
        assert_eq!(state.pointer_for_frame(), Some(at), "pointing lights");
        state.press_at(at);
        assert_eq!(
            state.pointer_for_frame(),
            Some(at),
            "a press alone is no drag"
        );
        let far = gpui::point(gpui::px(160.0), gpui::px(130.0));
        assert!(state.pointer_moved(far, true));
        assert_eq!(state.pointer_for_frame(), None, "no light during the drag");
        assert_eq!(state.pointed, None);
        state.release(far);
        assert_eq!(
            state.pointer_for_frame(),
            Some(far),
            "pointing lights again"
        );
    }

    #[test]
    fn a_click_does_what_it_was_pressed_on_also_when_the_picture_moved_before_it_was_let_go() {
        use crate::canvas::parts_frame::Hit;
        let hit = |target| Hit {
            target,
            area: gpui::Bounds {
                origin: gpui::point(90.0, 90.0),
                size: gpui::size(60.0, 40.0),
            },
            group: 0,
        };
        let (first, second) = (Target::Bridge(0), Target::Bridge(1));
        let mut state = PartsState::new();
        {
            let mut memo = state.memo.borrow_mut();
            memo.origin = Some(gpui::point(0.0, 0.0));
            memo.hits = vec![hit(first)];
        }
        let at = gpui::point(gpui::px(110.0), gpui::px(105.0));
        state.press_at(at);
        // A panel slides in, and another thing is under the pointer now.
        state.memo.borrow_mut().hits = vec![hit(second)];
        assert_eq!(state.target_at(at), Some(second));
        assert_eq!(
            state.release(at),
            PartsClick::Target(Some(first)),
            "the click is on what the mouse button went down on"
        );
        // A press on nothing is a click on nothing.
        state.memo.borrow_mut().hits.clear();
        state.press_at(at);
        state.memo.borrow_mut().hits = vec![hit(second)];
        assert_eq!(state.release(at), PartsClick::Target(None));
    }

    #[test]
    fn a_tour_follows_the_requests_one_after_the_other() {
        let (root, picture) = sample::picture("tour");
        let ways: Vec<usize> = (0..picture.ways.len())
            .filter(|&b| picture.ways[b].is_some())
            .collect();
        assert!(ways.len() > 1, "the sample has more than one request");
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        // Following one request alone does not lead on.
        assert!(state.start_following(ways[0]));
        assert_eq!(state.next_request(), None);
        assert!(!state.mode_now().next_request);
        assert!(state.leave(false));

        assert!(state.start_tour());
        for (k, &bridge) in ways.iter().enumerate() {
            assert_eq!(state.follow.unwrap().way, WayAt::Request(bridge));
            assert_eq!(state.follow.unwrap().stop, 0, "each request from its start");
            let more = k + 1 < ways.len();
            assert_eq!(state.mode_now().next_request, more);
            assert_eq!(state.go_to_next_request(), more);
        }
        assert!(state.leave(false));
        assert_eq!(state.next_request(), None, "leaving ends the tour");
    }

    /// The keys of the frame on the last stop of the followed request.
    fn keys_at_last_stop(state: &mut PartsState, root: &Path) -> Vec<ActionKey> {
        use crate::canvas::parts_frame::{build_frame, DrawOp, FrameInput, PartsColors, Thing};
        let count = state.way().unwrap().stops.len();
        while state.follow.unwrap().stop + 1 < count {
            state.step(1);
        }
        let picture = state.picture(root).unwrap();
        let colors = PartsColors::of(&crate::theme::ThemeTokens::static_noir());
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: state.mode_now().with(&picture, 1424.0, true),
            },
            &crate::canvas::parts_svg::FontMeasure::new(&crate::canvas::parts_svg::fonts_folder()),
        );
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Button {
                    what: Thing::Key(key),
                    ..
                } => Some(*key),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn on_a_tour_intermediate_last_stops_keep_back_and_next_and_the_final_one_says_done() {
        let (root, picture) = sample::picture("tour-keys");
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.start_tour());
        assert_eq!(
            keys_at_last_stop(&mut state, &root),
            [ActionKey::Back, ActionKey::Next]
        );
        assert!(state.step_walk(1));
        assert_eq!(state.follow.unwrap().stop, 0);
        assert!(state.prev_request().is_some());
        assert!(state.step_walk(-1));
        assert!(state.step_walk(1));
        while state.go_to_next_request() {}
        assert_eq!(
            keys_at_last_stop(&mut state, &root),
            [ActionKey::Back, ActionKey::Done]
        );
    }

    #[test]
    fn the_arrow_keys_walk_the_blocks_from_the_start() {
        let (root, picture) = sample::picture("select");
        let start = picture.words.start.as_ref().unwrap().block;
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.select_step(1, 0));
        assert_eq!(
            state.selected,
            Some(Target::Block(start)),
            "first the start"
        );
        state.select_step(0, 1);
        let Some(Target::Block(below)) = state.selected else {
            panic!("a block")
        };
        assert_ne!((below.ground, below.slab), (start.ground, start.slab));
        state.select_step(0, -1);
        let Some(Target::Block(back)) = state.selected else {
            panic!("a block")
        };
        assert_eq!((back.ground, back.slab), (start.ground, start.slab));
    }
}

/// The screens of the picture by feature (boards B3 and B4): what they
/// draw and what their keys do, with a canned answer stored on
/// `fixtures/webapp`.
#[cfg(test)]
mod feature_screens {
    use super::*;
    use crate::canvas::parts_follow::WaySource;
    use crate::canvas::parts_frame::Measure;
    use crate::canvas::parts_frame::{
        build_frame, DrawOp, Frame, FrameInput, PartsColors, Thing, PICTURE_BOTTOM,
    };
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::ThemeTokens;
    use und_core::layout_parts::PartsScene;

    fn picture() -> &'static (PathBuf, PartsPicture) {
        static PICTURE: std::sync::OnceLock<(PathBuf, PartsPicture)> = std::sync::OnceLock::new();
        PICTURE.get_or_init(|| sample::explained("screens", |_| {}))
    }

    fn state() -> PartsState {
        let (root, picture) = picture();
        let mut state = PartsState::new();
        state.open(root, Some(picture.clone()));
        state
    }

    fn frame(state: &PartsState, picture: &PartsPicture) -> Frame {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let mode = state.mode_now();
        let (scene, words) = mode.scene(picture);
        let room = (1424.0, 838.0);
        build_frame(
            &FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(picture, room.0, true),
            },
            &FontMeasure::new(&fonts_folder()),
        )
    }

    fn texts(ops: &[DrawOp], what: impl Fn(Thing) -> bool) -> String {
        ops.iter()
            .filter(|op| what(op.what()))
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn run(state: &mut PartsState, key: &str) -> bool {
        match state.feature_key(key) {
            Some(FeatureKey::Press(action)) => state.run_feature_action(action),
            Some(FeatureKey::Walk(feature)) => state.start_walk(feature),
            Some(FeatureKey::Nothing) | None => false,
        }
    }

    /// Every point of the picture by feature, at both window sizes, finds
    /// a block of the scene drawn or nothing, and a click there never
    /// fails.
    #[test]
    fn a_point_on_the_picture_by_feature_finds_a_block_of_that_picture() {
        let (_, picture) = picture();
        let features = picture.features.as_ref().unwrap();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        for room in [(1280.0_f32, 800.0_f32), (1424.0, 838.0)] {
            let mut state = state();
            assert!(state.show_by_feature());
            let mode = state.mode_now();
            let (scene, words) = mode.scene(picture);
            let frame = build_frame(
                &FrameInput {
                    scene,
                    words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(picture, room.0, true),
                },
                &measure,
            );
            state.memo.borrow_mut().take_dt(
                frame.view,
                frame.hits.clone(),
                frame.notes.clone(),
                point(0.0, 0.0),
                true,
                room,
                0.0,
            );
            let mut blocks = 0;
            for y in (0..room.1 as u32).step_by(4) {
                for x in (0..room.0 as u32).step_by(4) {
                    let at = point(gpui::px(x as f32), gpui::px(y as f32));
                    let target = state.target_at(at);
                    if let Some(Target::Block(block)) = target {
                        blocks += 1;
                        assert!(
                            features
                                .scene
                                .grounds
                                .get(block.ground)
                                .and_then(|ground| ground.slabs.get(block.slab))
                                .and_then(|slab| slab.blocks.get(block.block))
                                .is_some(),
                            "{x},{y} in {room:?}: {block:?} is not on the picture by feature"
                        );
                    }
                    state.click_feature(target);
                }
            }
            assert!(blocks > 0, "some points are on blocks");
        }
    }

    #[test]
    fn way_one_shows_the_project_by_what_it_does() {
        let (_, picture) = picture();
        let mut state = state();
        assert!(state.show_by_feature());
        let frame = frame(&state, picture);
        let line = texts(&frame.ops, |what| what == Thing::TopLine);
        assert!(
            line.starts_with("scan-videos lets you upload a video"),
            "{line}"
        );
        assert_eq!(texts(&frame.ops, |what| what == Thing::Mark), "");
        let names = texts(&frame.ops, |what| matches!(what, Thing::FeatureName(_)));
        assert_eq!(
            names,
            "uploading a video looking at past scans keeping scans on the server"
        );
        assert_eq!(
            texts(&frame.ops, |what| matches!(what, Thing::KeyWords(_))),
            "How it works Exact map Make it yours Add visual"
        );
        assert!(frame
            .ops
            .iter()
            .any(|op| op.what() == Thing::Key(ActionKey::Walk)));
        assert!(frame
            .ops
            .iter()
            .any(|op| op.what() == Thing::Key(ActionKey::Exact)));
    }

    #[test]
    fn e_shows_the_exact_picture_and_e_again_comes_back() {
        let (_, picture) = picture();
        let mut state = state();
        // Before way 1, `E` is not a key of these screens.
        assert_eq!(state.feature_key("e"), None);
        state.show_by_feature();
        assert_eq!(
            state.feature_key("e"),
            Some(FeatureKey::Press(ActionKey::Exact))
        );
        assert!(run(&mut state, "e"));
        assert_eq!(state.by_feature, Some(false));
        let exact = frame(&state, picture);
        assert!(!exact
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::FeatureName(_))));
        let keys = texts(&exact.ops, |what| matches!(what, Thing::KeyWords(_)));
        assert!(keys.starts_with("See what happens What it does"), "{keys}");
        assert!(run(&mut state, "e"));
        assert!(state.shows_by_feature());
        let back = frame(&state, picture);
        assert!(back
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::FeatureName(_))));
    }

    #[test]
    fn enter_walks_the_lead_feature_with_the_agents_words() {
        let (_, picture) = picture();
        let mut state = state();
        state.show_by_feature();
        assert!(run(&mut state, "enter"));
        let way = state.way().expect("a feature is walked");
        assert_eq!(
            way.source,
            WaySource::Feature("uploading-a-video".to_string())
        );
        assert_eq!(way.stops.len(), 6);
        let frame = frame(&state, picture);
        // The title is the agent's sentence for the first stop.
        assert_eq!(
            texts(&frame.ops, |what| what == Thing::TopLine),
            "this is where the app starts. it asks for a new scan first"
        );
        // A numbered flag on each stop that stands on the picture.
        let flags: std::collections::BTreeSet<usize> = frame
            .ops
            .iter()
            .filter_map(|op| match op.what() {
                Thing::Flag(n) => Some(n),
                _ => None,
            })
            .collect();
        let standing = way
            .stops
            .iter()
            .filter(|stop| stop.on != StopOn::Nowhere)
            .count();
        assert_eq!(flags.len(), standing);
        assert!(standing >= 5, "{standing} stops stand on the picture");
        // Next and back are marks, so only "got it" has words.
        assert_eq!(
            texts(&frame.ops, |what| matches!(what, Thing::KeyWords(_))),
            "Got it"
        );
        let buttons: Vec<ActionKey> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Button {
                    what: Thing::Key(key),
                    ..
                } => Some(*key),
                _ => None,
            })
            .collect();
        assert_eq!(
            buttons,
            [ActionKey::Back, ActionKey::Next, ActionKey::GotIt]
        );

        // At the server's stop: the agent's sentence is the title, under it
        // who wrote it and the warning; the tray shows the file and the
        // code with its line lit.
        while state.follow.unwrap().stop < 3 {
            assert!(run(&mut state, "right"));
        }
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        if let Some(follow) = state.follow.as_mut() {
            let long_ago = Instant::now()
                .checked_sub(std::time::Duration::from_secs(30))
                .unwrap();
            follow.step_at = long_ago;
            follow.began = long_ago;
        }
        let server_stop = self::frame(&state, picture);
        let ops = &server_stop.ops;
        let title = texts(ops, |what| what == Thing::TopLine);
        assert!(
            title.starts_with("this is where the server creates the scan"),
            "{title}"
        );
        // Who wrote the words shows on hover; under the title only the
        // agent's notes.
        let mark = texts(ops, |what| what == Thing::Mark);
        assert!(!mark.contains("wrote this"), "{mark}");
        let place = texts(ops, |what| what == Thing::PanelPlace);
        assert!(place.starts_with("backend/app/api/scans.py:"), "{place}");
        assert!(
            ops.iter().any(|op| matches!(
                op,
                DrawOp::Rect {
                    what: Thing::PanelBand,
                    ..
                }
            )),
            "the stop's line is lit"
        );
        // Per-step warnings collapse into a compact clickable pill by default
        // so they never push the walkthrough layout down on every step.
        let pill = ops.iter().find_map(|op| match op {
            DrawOp::Text {
                text,
                color,
                what: Thing::WalkWarningPill,
                ..
            } if text.contains("warning") => Some(color),
            _ => None,
        });
        assert_eq!(pill, Some(&colors.claim));
        assert!(
            server_stop
                .hits
                .iter()
                .any(|h| h.target == Target::WalkWarningPill),
            "warning pill has a clickable hit target"
        );
        // Expanding the pill reveals the full warning sentence in `colors.claim`.
        state.toggle_walk_warning_expanded();
        let expanded = self::frame(&state, picture);
        let warning = expanded.ops.iter().find_map(|op| match op {
            DrawOp::Text {
                text,
                color,
                what: Thing::Mark,
                ..
            } if text.contains("SCANS") => Some(color),
            _ => None,
        });
        assert_eq!(warning, Some(&colors.claim));
    }

    #[test]
    fn pointing_at_a_walked_step_s_title_says_who_wrote_it() {
        let (_, picture) = picture();
        let mut state = state();
        state.show_by_feature();
        assert!(run(&mut state, "enter"));
        let way = state.way().unwrap().clone();
        let WaySource::Feature(key) = &way.source else {
            panic!("a feature is walked")
        };
        let made_at = picture
            .features
            .as_ref()
            .unwrap()
            .said
            .explained
            .features
            .iter()
            .find(|feature| &feature.key == key)
            .unwrap()
            .made_at;
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let still = frame(&state, picture);
        let title = still
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Text {
                    at,
                    what: Thing::TopLine,
                    ..
                } => Some(*at),
                _ => None,
            })
            .expect("a title");
        let mode = state.mode_now();
        let (scene, words) = mode.scene(picture);
        let mut with = mode.with(picture, 1424.0, true);
        with.now_ms = made_at + 2 * 3_600_000 + 60_000;
        let hinted = build_frame(
            &FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: Some(point(title.x + 6.0, title.y + 10.0)),
                press: None,
                follow: [None; 3],
                mode: with,
            },
            &measure,
        );
        let hint = texts(&hinted.ops, |what| what == Thing::PointerHint);
        assert!(
            hint.contains("written by Claude Code from your code, 2 hours ago"),
            "{hint}"
        );
    }

    #[test]
    fn the_walk_moves_with_the_arrows_and_leaves_with_g_or_escape() {
        let mut state = state();
        state.show_by_feature();
        assert!(run(&mut state, "enter"));
        assert_eq!(state.follow.unwrap().stop, 0);
        assert!(!run(&mut state, "left"), "nothing before the first stop");
        assert!(run(&mut state, "right"));
        assert!(run(&mut state, "right"));
        assert_eq!(state.follow.unwrap().stop, 2);
        assert!(run(&mut state, "left"));
        assert_eq!(state.follow.unwrap().stop, 1);
        // On the last stop there is no next; Enter keeps the person's own words.
        while state.follow.unwrap().stop < 5 {
            assert!(run(&mut state, "right"));
        }
        assert_eq!(state.feature_key("right"), Some(FeatureKey::Nothing));
        assert_eq!(
            state.feature_key("enter"),
            Some(FeatureKey::Press(ActionKey::KeepSaid))
        );
        assert!(run(&mut state, "g"));
        assert!(state.follow.is_none());
        assert!(state.shows_by_feature(), "back on the picture by feature");
        // Escape leaves the walk too.
        assert!(run(&mut state, "enter"));
        assert!(state.leave(false));
        assert!(state.follow.is_none() && state.shows_by_feature());
        // A number key walks the feature in that place.
        assert!(run(&mut state, "2"));
        let way = state.way().unwrap();
        assert_eq!(
            way.source,
            WaySource::Feature("looking-at-past-scans".to_string())
        );
        // It has no way of its own: its blocks, with the feature's words.
        assert!(way.stops.iter().all(|stop| stop.said.as_deref()
            == Some("the web app asks the server for the scans it keeps and shows them")));
    }

    #[test]
    fn a_click_on_a_features_name_selects_it_and_enter_walks_it() {
        use crate::canvas::parts_edit::{Answer, EditChange, EditKey};
        let (_, picture) = picture();
        let mut state = state();
        state.show_by_feature();
        let frame = frame(&state, picture);
        let name = frame
            .hits
            .iter()
            .find(|hit| matches!(hit.target, Target::Feature(_)))
            .expect("a name to click");
        assert!(state.click_feature(Some(name.target)));
        assert!(state.follow.is_none());
        let Answer::Change(EditChange::Walk(key)) = state.edit_key(EditKey::Enter) else {
            panic!("Enter walks the selected feature");
        };
        assert!(state.start_walk(state.feature_place(&key).unwrap()));
        assert!(matches!(
            state.follow.map(|follow| follow.way),
            Some(WayAt::Feature(_))
        ));
    }

    #[test]
    fn a_stop_whose_file_changed_is_left_out() {
        let (_, picture) = sample::explained("changed", |root| {
            let file = root.join("backend/app/api/scans.py");
            let text = std::fs::read_to_string(&file).unwrap();
            std::fs::write(&file, format!("# moved\n{text}")).unwrap();
        });
        let features = picture.features.as_ref().unwrap();
        let lead = features.lead().unwrap();
        let walk = &features.walks[lead];
        assert_eq!(
            walk.stops.len(),
            4,
            "the two stops in scans.py are left out"
        );
        assert!(walk
            .stops
            .iter()
            .all(|stop| stop.path != "backend/app/api/scans.py"));
    }

    #[test]
    fn with_no_stored_features_nothing_changes() {
        let (root, picture) = sample::picture("no-features");
        assert!(picture.features.is_none());
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(!state.show_by_feature());
        for key in ["enter", "e", "1", "g"] {
            assert_eq!(state.feature_key(key), None, "{key}");
        }
        assert!(state.start_tour(), "way 1 follows the requests");
    }

    /// Each block's name lies inside its block's top face, left to right,
    /// at the size it is drawn.
    fn assert_names_fit(frame: &Frame, scene: &PartsScene, measure: &dyn Measure, label: &str) {
        let view = frame.view.as_ref().expect("a view");
        let mut named = 0;
        for op in &frame.ops {
            let DrawOp::Text {
                text,
                at,
                size,
                line_height,
                what: Thing::BlockName(block),
                ..
            } = op
            else {
                continue;
            };
            named += 1;
            let slab = scene.slab(und_core::layout_parts::SlabRef {
                ground: block.ground,
                slab: block.slab,
            });
            let a = scene.block(*block).area;
            let top = slab.area.y + slab.area.height + a.height;
            let roof = [
                view.at(a.x, top, a.z),
                view.at(a.x + a.width, top, a.z),
                view.at(a.x + a.width, top, a.z + a.depth),
                view.at(a.x, top, a.z + a.depth),
            ];
            let left = roof.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            let right = roof.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            let width = measure.width(text, *size, gpui::FontWeight::NORMAL, true);
            assert!(
                at.x >= left - 0.5 && at.x + width <= right + 0.5,
                "{label}: {text} ({width:.0} px at {:.0}) is wider than its roof ({left:.0} to {right:.0})",
                at.x
            );
            // Its line lies across the middle of the roof.
            let middle = at.y + line_height / 2.0;
            let (low, high) = (
                roof.iter().map(|p| p.y).fold(f32::MAX, f32::min),
                roof.iter().map(|p| p.y).fold(f32::MIN, f32::max),
            );
            assert!(
                middle > low && middle < high,
                "{label}: {text} is off its roof"
            );
            assert!(*size >= 8.0, "{label}: {text} is drawn at {size:.1} px");
        }
        assert!(named > 0, "{label}: no names");
    }

    #[test]
    fn a_project_without_a_server_shows_its_areas_and_walks_with_call_lines() {
        for name in ["typescript", "rust", "eight"] {
            let (root, picture) = areas(name);
            let features = picture.features.as_ref().expect("features");
            assert!(!picture.has_exact(), "{name}");
            let mut state = PartsState::new();
            state.open(root, Some(picture.clone()));
            assert!(state.show_by_feature());
            // Board B3: an area per feature with its name, every block
            // named, the agent's sentence and its mark; no bridge, no part
            // name, no key for an exact picture there is not.
            let b3 = frame(&state, picture);
            let scene = &features.scene;
            assert!(
                scene.bridges.is_empty() && !scene.grounds.is_empty(),
                "{name}"
            );
            let areas = scene.grounds.len();
            let feature_names = b3
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op,
                        DrawOp::Text {
                            what: Thing::FeatureName(_),
                            ..
                        }
                    )
                })
                .count();
            assert_eq!(feature_names, areas, "{name}");
            let blocks: usize = scene
                .grounds
                .iter()
                .flat_map(|ground| &ground.slabs)
                .map(|slab| slab.blocks.len())
                .sum();
            let names = b3
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op,
                        DrawOp::Text {
                            what: Thing::BlockName(_),
                            ..
                        }
                    )
                })
                .count();
            assert_eq!(names, blocks, "{name}");
            assert_eq!(texts(&b3.ops, |what| what == Thing::Mark), "");
            assert!(!texts(&b3.ops, |what| what == Thing::TopLine).is_empty());
            for op in &b3.ops {
                assert!(
                    !matches!(
                        op.what(),
                        Thing::Bridge(_) | Thing::Tag(_) | Thing::GroundName(_) | Thing::Call(_)
                    ),
                    "{name}: {:?}",
                    op.what()
                );
            }
            let keys = texts(&b3.ops, |what| matches!(what, Thing::KeyWords(_)));
            assert!(!keys.contains("exact"), "{name}: {keys}");
            assert_eq!(state.feature_key("e"), Some(FeatureKey::Nothing), "{name}");
            assert!(!state.switch_exact(), "{name}");
            // The agent's warning is in its red.
            let colors = PartsColors::of(&ThemeTokens::static_noir());
            if name != "eight" {
                let warned = b3.ops.iter().any(|op| {
                    matches!(op, DrawOp::Text { color, what: Thing::Note(crate::canvas::parts_frame::NoteKind::Said(_)), mono: false, .. }
                        if gpui::Hsla { a: 1.0, ..*color } == colors.claim)
                });
                assert!(warned, "{name}: the warning in red");
            }

            // Board B4: Enter walks the lead feature. The call from each
            // stop to the next draws on the ground as the reader comes to
            // it; none before.
            if !run(&mut state, "enter") {
                assert_eq!(name, "eight", "only the program of eight has no way");
                continue;
            }
            let way = state.way().expect("a way").clone();
            let calls_on = |frame: &Frame| -> std::collections::BTreeSet<usize> {
                frame
                    .ops
                    .iter()
                    .filter_map(|op| match op.what() {
                        Thing::Call(n) => Some(n),
                        _ => None,
                    })
                    .collect()
            };
            let mut drawn_any = false;
            for stop in 0..way.stops.len() {
                if stop > 0 {
                    assert!(state.step(1));
                }
                let frame = frame(&state, picture);
                let expected: std::collections::BTreeSet<usize> = (1..=stop)
                    .filter(|&n| match (way.stops[n - 1].on, way.stops[n].on) {
                        (StopOn::Block(a), StopOn::Block(b)) => a.ground == b.ground && a != b,
                        _ => false,
                    })
                    .collect();
                assert_eq!(calls_on(&frame), expected, "{name}, stop {stop}");
                drawn_any |= !expected.is_empty();
                // The title speaks the stop's sentence.
                let said = way.stops[stop].said.clone().unwrap_or_default();
                let sentence = texts(&frame.ops, |what| what == Thing::TopLine);
                assert!(!said.is_empty(), "{name}, stop {stop}");
                // The words are laid out piece by piece: compare the letters.
                let letters = |text: &str| text.split_whitespace().collect::<String>();
                assert_eq!(letters(&sentence), letters(&said), "{name}, stop {stop}");
                assert!(
                    !texts(&frame.ops, |what| what == Thing::Mark).contains("wrote this"),
                    "{name}, stop {stop}"
                );
            }
            assert!(drawn_any, "{name}: some calls are drawn");
            // Esc: the picture by feature again, with no call lines.
            assert!(state.leave(false));
            assert!(calls_on(&frame(&state, picture)).is_empty(), "{name}");
        }
    }

    #[test]
    fn every_block_name_fits_its_roof_at_any_window_size() {
        for (name, (root, picture)) in pictures() {
            names_fit_on(name, root, picture);
        }
    }

    /// The webapp, and the three projects with no server.
    fn pictures() -> Vec<(&'static str, &'static (PathBuf, PartsPicture))> {
        vec![
            ("webapp", picture()),
            ("typescript", areas("typescript")),
            ("rust", areas("rust")),
            ("eight", areas("eight")),
        ]
    }

    fn areas(name: &str) -> &'static (PathBuf, PartsPicture) {
        static PICTURES: std::sync::OnceLock<Vec<(String, (PathBuf, PartsPicture))>> =
            std::sync::OnceLock::new();
        let all = PICTURES.get_or_init(|| {
            ["typescript", "rust", "eight"]
                .into_iter()
                .map(|name| (name.to_string(), sample::areas(name)))
                .collect()
        });
        &all.iter().find(|(n, _)| n == name).expect("a sample").1
    }

    fn names_fit_on(name: &str, root: &Path, picture: &PartsPicture) {
        let measure = FontMeasure::new(&fonts_folder());
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        for window in [1100.0_f32, 1424.0, 1920.0] {
            for walking in [false, true] {
                for turn in [0.0_f32, 90.0, 180.0, 270.0] {
                    let mut state = PartsState::new();
                    state.open(root, Some(picture.clone()));
                    state.show_by_feature();
                    if walking {
                        assert!(run(&mut state, "enter"));
                    }
                    // While walking, at each of the feature's stops in turn.
                    let stops = state.features().map_or(0, |features| {
                        features.walks[features.lead().unwrap()].stops.len()
                    });
                    for step in 0..if walking { stops } else { 1 } {
                        if step > 0 {
                            assert!(state.step(1));
                        }
                        let mode = state.mode_now();
                        let (scene, words) = mode.scene(picture);
                        // The code is in the tray: the picture keeps the
                        // window's width while walking too.
                        let room = (window, 838.0);
                        let frame = build_frame(
                            &FrameInput {
                                scene,
                                words,
                                camera: crate::canvas::stack::StackCamera {
                                    turn: FIRST_CAMERA.turn + turn,
                                    ..FIRST_CAMERA
                                },
                                colors: &colors,
                                size: room,
                                t: 30.0,
                                reduce_motion: true,
                                pointer: None,
                                press: None,
                                follow: [None; 3],
                                mode: mode.with(picture, room.0, true),
                            },
                            &measure,
                        );
                        let label = format!(
                            "{name}, {window} px, walking {walking}, turned {turn}, step {step}"
                        );
                        assert_names_fit(&frame, scene, &measure, &label);
                        // No feature's name is cut by the window's edge.
                        for op in &frame.ops {
                            if let DrawOp::Text {
                                text,
                                at,
                                size,
                                weight,
                                what: Thing::FeatureName(_),
                                ..
                            } = op
                            {
                                let width = measure.width(text, *size, *weight, false);
                                assert!(
                                    at.x >= 0.0 && at.x + width <= room.0 + 0.5,
                                    "{label}: {text} is cut"
                                );
                            }
                        }
                        // While a feature is walked, the view frames its stops: each
                        // of their blocks is named at the normal size (at 1100 px
                        // at least 10 px) and lies inside the picture; in a narrow
                        // window at least the stop the reader is at. A name is
                        // left out rather than drawn under 10 px.
                        if walking {
                            let (at, at_stop, _, _) = mode.follow.unwrap();
                            let way = picture.way(at).unwrap();
                            // The tray of the step's code takes the bottom of
                            // the window: a name may be drawn smaller than
                            // its normal size, never under 10 px.
                            let least = 10.0;
                            for (stop_at, stop) in way.stops.iter().enumerate() {
                                let StopOn::Block(block) = stop.on else {
                                    continue;
                                };
                                // In a narrow window the other stops may be out of
                                // the frame, their names left out.
                                // So too on a picture turned round, whose
                                // stops need more height than the tray leaves.
                                if (window < 1424.0 || turn != 0.0) && stop_at != at_stop {
                                    continue;
                                }
                                let (name, at, size) = frame
                                    .ops
                                    .iter()
                                    .find_map(|op| match op {
                                        DrawOp::Text {
                                            text,
                                            at,
                                            size,
                                            what: Thing::BlockName(b),
                                            ..
                                        } if *b == block => Some((text, *at, *size)),
                                        _ => None,
                                    })
                                    .unwrap_or_else(|| panic!("{label}: a stop has no name"));
                                assert!(size >= least - 0.01, "{label}: {name} is {size} px");
                                let width =
                                    measure.width(name, size, gpui::FontWeight::NORMAL, true);
                                let inside = at.x >= 0.0
                                    && at.x + width <= room.0
                                    && at.y >= 0.0
                                    && at.y <= room.1 - PICTURE_BOTTOM;
                                assert!(inside, "{label}: {name} is outside the picture");
                            }
                            for op in &frame.ops {
                                if let DrawOp::Text {
                                    text,
                                    size,
                                    what: Thing::BlockName(_),
                                    ..
                                } = op
                                {
                                    assert!(*size >= 10.0 - 0.01, "{label}: {text} is {size} px");
                                }
                            }
                            continue;
                        }
                        // A note keeps clear of every part's name, in every
                        // direction, so the two never read as one line.
                        let letters = |op: &DrawOp| match op {
                            DrawOp::Text {
                                text,
                                at,
                                size,
                                weight,
                                mono,
                                ..
                            } => Some((
                                text.clone(),
                                *at,
                                measure.width(text, *size, *weight, *mono),
                                *size,
                            )),
                            _ => None,
                        };
                        let clear = crate::canvas::parts_frame::PART_NAME_CLEAR;
                        for name in frame
                            .ops
                            .iter()
                            .filter(|op| matches!(op.what(), Thing::GroundName(_)))
                            .filter_map(letters)
                        {
                            for note in frame
                                .ops
                                .iter()
                                .filter(|op| matches!(op.what(), Thing::Note(_)))
                                .filter_map(letters)
                            {
                                let apart_x = note.1.x >= name.1.x + name.2 + clear
                                    || name.1.x >= note.1.x + note.2 + clear;
                                let apart_y = note.1.y >= name.1.y + 1.2 * name.3 + clear
                                    || name.1.y >= note.1.y + 1.2 * note.3 + clear;
                                assert!(
                                    apart_x || apart_y,
                                    "{label}: the note word {:?} is near the part name {:?}",
                                    note.0,
                                    name.0
                                );
                            }
                        }
                        // On the picture by feature every block has its name.
                        let blocks = frame
                            .ops
                            .iter()
                            .filter_map(|op| match op.what() {
                                Thing::Block(at) => Some(at),
                                _ => None,
                            })
                            .collect::<std::collections::BTreeSet<_>>();
                        let names = frame
                            .ops
                            .iter()
                            .filter_map(|op| match op.what() {
                                Thing::BlockName(at) => Some(at),
                                _ => None,
                            })
                            .collect::<std::collections::BTreeSet<_>>();
                        assert_eq!(blocks, names, "{label}");
                    }
                }
            }
        }
    }

    #[test]
    fn lesson_walk_state_steps_scrolls_restores_code_tray_and_handles_read_again() {
        use crate::canvas::parts_tray::BlockCode;
        use und_core::enrich::{Lesson, Segment};

        let (root, picture, index) = sample::picture_and_index("lesson-state", &[sample::FILES]);
        sample::write(&root);
        let api_path = "src/api.ts";
        let api_text = std::fs::read_to_string(root.join(api_path)).unwrap();
        let client_path = "src/client.ts";
        let client_text = std::fs::read_to_string(root.join(client_path)).unwrap();

        let block_for = |path: &str| -> BlockRef {
            picture
                .words
                .file_ids
                .iter()
                .enumerate()
                .find_map(|(g, slabs)| {
                    slabs.iter().enumerate().find_map(|(s, id)| {
                        (id == path && !picture.scene.grounds[g].slabs[s].blocks.is_empty())
                            .then_some(BlockRef {
                                ground: g,
                                slab: s,
                                block: 0,
                            })
                    })
                })
                .unwrap_or_else(|| panic!("block for {path}"))
        };
        let api_block = block_for(api_path);
        let client_block = block_for(client_path);

        // Long text (25 lines) for testing walk tray scrolling too.
        let mut long_api_text = api_text.clone();
        for i in 1..=20 {
            long_api_text.push_str(&format!("// extra line {i}\n"));
        }
        std::fs::write(root.join(api_path), &long_api_text).unwrap();
        let line_count = long_api_text.lines().count() as u32;
        let lesson = Lesson {
            path: api_path.to_string(),
            parts: vec![
                Segment {
                    from: 1,
                    to: 1,
                    text: "Pulls in the JSON helpers used by every API call.".to_string(),
                },
                Segment {
                    from: 3,
                    to: line_count,
                    text: "Defines the API functions that send scan requests to the server."
                        .to_string(),
                },
            ],
            text: long_api_text.clone(),
        };

        // Verify lesson_way maps top-level imports to the file/slab and
        // function lines to the innermost function node.
        let way = lesson_way(&index, &picture.scene, api_path, &lesson);
        assert_eq!(way.source, WaySource::Lesson(api_path.to_string()));
        assert_eq!(way.stops.len(), 2);
        assert_eq!((way.stops[0].line, way.stops[0].last), (1, 1));
        assert_eq!((way.stops[1].line, way.stops[1].last), (3, line_count));
        assert_eq!(way.stops[1].name, "createScan");
        assert!(matches!(way.stops[1].on, StopOn::Block(_)));

        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        state.memo.borrow_mut().room = Some((1280.0, 800.0));

        // Opening a block starts with no file_key until the lookup finishes.
        state.open_block_code(BlockCode::of(
            api_block,
            api_path,
            &long_api_text,
            None,
            None,
        ));
        assert_eq!(state.file_key(), None);

        // Stale async lookup after switching blocks is ignored.
        let stale_seq = state.begin_file_lesson_lookup(api_path.to_string());
        state.open_block_code(BlockCode::of(
            client_block,
            client_path,
            &client_text,
            None,
            None,
        ));
        assert!(!state.finish_file_lesson_lookup(stale_seq, api_path, Some(lesson.clone())));
        assert_eq!(state.file_key(), None);

        // Valid lookup for the currently open block surfaces WalkFile.
        state.open_block_code(BlockCode::of(
            api_block,
            api_path,
            &long_api_text,
            None,
            None,
        ));
        let seq = state.begin_file_lesson_lookup(api_path.to_string());
        assert!(state.finish_file_lesson_lookup(seq, api_path, Some(lesson.clone())));
        assert_eq!(state.file_key(), Some(ActionKey::WalkFile));

        // Foreign map never offers WalkFile or starts a lesson walk.
        let mut foreign_pic = picture.clone();
        foreign_pic.foreign = true;
        let mut foreign_state = PartsState::new();
        foreign_state.open(&root, Some(foreign_pic));
        foreign_state.open_block_code(BlockCode::of(
            api_block,
            api_path,
            &long_api_text,
            None,
            None,
        ));
        foreign_state.set_file_lesson(api_path, Some(lesson.clone()));
        assert_eq!(foreign_state.file_key(), None);
        assert!(!foreign_state.start_lesson(&index));

        // Start lesson walk, step Next/Back, scroll long part, reset scroll on step.
        assert!(state.start_lesson(&index));
        assert_eq!(state.follow.unwrap().way, WayAt::Lesson);
        assert_eq!(state.follow.unwrap().stop, 0);
        assert!(state.block_code_at().is_none());
        assert_eq!(state.mode_now().walk_changed, None);

        assert!(state.step(1));
        assert_eq!(state.follow.unwrap().stop, 1);
        assert!(state.scroll_follow(2), "long part scrolls in walk tray");
        assert_eq!(state.follow.unwrap().scroll, 2);
        assert!(state.step(-1));
        assert_eq!(state.follow.unwrap().stop, 0);
        assert_eq!(state.follow.unwrap().scroll, 0, "stepping resets scroll");

        // Done (end_lesson_walk) restores the file's code tray.
        assert!(state.end_lesson_walk(false));
        assert!(state.follow.is_none());
        assert!(state.lesson.is_none());
        assert_eq!(state.block_code_at(), Some(api_block));
        assert_eq!(state.file_key(), Some(ActionKey::WalkFile));

        // First Esc returns to the file's code tray; second Esc closes it.
        assert!(state.start_lesson(&index));
        assert!(state.end_lesson_walk(false));
        assert_eq!(state.block_code_at(), Some(api_block));
        assert!(state.close_block_code());
        assert!(state.block_code_at().is_none());

        // Mid-walk read_again after the file changes on disk keeps the walk
        // open on in-memory lesson.text with LESSON_CHANGED note.
        state.open_block_code(BlockCode::of(
            api_block,
            api_path,
            &long_api_text,
            None,
            None,
        ));
        state.set_file_lesson(api_path, Some(lesson.clone()));
        assert!(state.start_lesson(&index));
        std::fs::write(root.join(api_path), "// modified file\n").unwrap();
        state.read_again(&root, Some(picture.clone()));
        assert_eq!(state.follow.unwrap().way, WayAt::Lesson);
        assert_eq!(state.mode_now().walk_changed, Some(LESSON_CHANGED));
        assert_eq!(
            state.way().unwrap().stops[0].code[0].1,
            "import { getJson, postJson } from './client';"
        );
        // Stepping keeps the changed-file note on the lesson walk.
        assert!(state.step(1));
        assert_eq!(state.mode_now().walk_changed, Some(LESSON_CHANGED));
        // Ending the walk does not re-offer the now-stale lesson.
        assert!(state.end_lesson_walk(false));
        assert_eq!(state.block_code_at(), Some(api_block));
        assert_eq!(state.file_key(), None);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn file_key_matrix_and_lesson_offer_lifecycle() {
        use crate::canvas::parts_explain::ExplainRun;
        use crate::canvas::parts_tray::BlockCode;
        use und_core::agents::AgentCommand;
        use und_core::enrich::{Lesson, Segment};

        let (root, picture, _index) =
            sample::picture_and_index("lesson-explain-state", &[sample::FILES]);
        sample::write(&root);
        let api_path = "src/api.ts";
        let client_path = "src/client.ts";
        let api_text = std::fs::read_to_string(root.join(api_path)).unwrap();
        let client_text = std::fs::read_to_string(root.join(client_path)).unwrap();

        let block_for = |path: &str| -> BlockRef {
            picture
                .words
                .file_ids
                .iter()
                .enumerate()
                .find_map(|(g, slabs)| {
                    slabs.iter().enumerate().find_map(|(s, id)| {
                        (id == path && !picture.scene.grounds[g].slabs[s].blocks.is_empty())
                            .then_some(BlockRef {
                                ground: g,
                                slab: s,
                                block: 0,
                            })
                    })
                })
                .unwrap_or_else(|| panic!("block for {path}"))
        };
        let api_block = block_for(api_path);
        let client_block = block_for(client_path);
        let lesson = Lesson {
            path: api_path.to_string(),
            parts: vec![Segment {
                from: 1,
                to: 1,
                text: "Imports the JSON helpers.".to_string(),
            }],
            text: api_text.clone(),
        };

        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        state.open_block_code(BlockCode::of(api_block, api_path, &api_text, None, None));

        // Loading -> None regardless of agent.
        let _seq = state.begin_file_lesson_lookup(api_path.to_string());
        state.can_offer = true;
        assert_eq!(state.file_key(), None);

        // No lesson + no agent -> None.
        state.can_offer = false;
        state.set_file_lesson(api_path, None);
        assert_eq!(state.file_key(), None);

        // No lesson + agent -> ExplainFile.
        state.can_offer = true;
        assert_eq!(state.file_key(), Some(ActionKey::ExplainFile));

        // Lesson + no agent -> WalkFile.
        state.can_offer = false;
        state.set_file_lesson(api_path, Some(lesson.clone()));
        assert_eq!(state.file_key(), Some(ActionKey::WalkFile));

        // Lesson + agent -> WalkFile.
        state.can_offer = true;
        assert_eq!(state.file_key(), Some(ActionKey::WalkFile));

        // Foreign map -> None for both lesson and no-lesson, even with an agent.
        let mut foreign_pic = picture.clone();
        foreign_pic.foreign = true;
        let mut foreign = PartsState::new();
        foreign.open(&root, Some(foreign_pic));
        foreign.can_offer = true;
        foreign.open_block_code(BlockCode::of(api_block, api_path, &api_text, None, None));
        foreign.set_file_lesson(api_path, None);
        assert_eq!(foreign.file_key(), None);
        foreign.set_file_lesson(api_path, Some(lesson));
        assert_eq!(foreign.file_key(), None);

        // Offer lifecycle on owned map with no lesson.
        state.set_file_lesson(api_path, None);
        let dummy = AgentCommand::Other(vec!["echo".into()]);
        assert!(state.begin_lesson_explain(ExplainRun::offer_lesson(
            &root,
            None,
            api_path,
            dummy.clone()
        )));
        assert_eq!(state.file_key(), None, "hidden while offer shows");
        assert!(state.mode_now().run.is_some());
        assert_eq!(
            state.explain_key("enter"),
            Some(FeatureKey::Press(ActionKey::Explain))
        );
        assert_eq!(
            state.explain_key("escape"),
            Some(FeatureKey::Press(ActionKey::NotNow))
        );
        assert_eq!(
            state.explain_key("a"),
            Some(FeatureKey::Press(ActionKey::OtherAgent))
        );
        // Code tray scroll keys still pass through during a file-lesson offer.
        assert_eq!(state.explain_key("down"), None);
        assert_eq!(state.explain_key("pagedown"), None);

        // "Not now" / Esc clears lesson_run without closing the code tray.
        assert!(state.end_lesson_explain());
        assert!(state.lesson_run.is_none());
        assert_eq!(state.block_code_at(), Some(api_block));
        assert_eq!(state.file_key(), Some(ActionKey::ExplainFile));

        // Switching blocks dismisses an idle offer.
        assert!(state.begin_lesson_explain(ExplainRun::offer_lesson(
            &root,
            None,
            api_path,
            dummy.clone()
        )));
        state.open_block_code(BlockCode::of(
            client_block,
            client_path,
            &client_text,
            None,
            None,
        ));
        assert!(state.lesson_run.is_none());

        // Closing the code tray dismisses an idle offer.
        state.set_file_lesson(client_path, None);
        assert!(state.begin_lesson_explain(ExplainRun::offer_lesson(
            &root,
            None,
            client_path,
            dummy
        )));
        assert!(state.close_block_code());
        assert!(state.lesson_run.is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn change_walk_state_steps_scrolls_ends_and_clears_on_read_again() {
        use und_core::impact::{ChangeStatus, ChangedPart, DiffLine, DiffLineKind, Symbol};

        let (root, picture, index) = sample::picture_and_index("change-state", &[sample::FILES]);
        let mut long_lines = Vec::new();
        for i in 1..=25_u32 {
            long_lines.push(DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(i),
                text: format!("const x{i} = {i};"),
            });
        }
        let parts = vec![
            ChangedPart {
                path: "src/api.ts".to_string(),
                status: ChangeStatus::Modified,
                from: 1,
                to: 25,
                function: Some(Symbol {
                    id: "src/api.ts#createScan".to_string(),
                    name: "createScan".to_string(),
                }),
                added_lines: 25,
                deleted_lines: 0,
                lines: long_lines,
            },
            ChangedPart {
                path: "src/gone.ts".to_string(),
                status: ChangeStatus::Deleted,
                from: 1,
                to: 1,
                function: None,
                added_lines: 0,
                deleted_lines: 1,
                lines: vec![DiffLine {
                    kind: DiffLineKind::Deleted,
                    old_line: Some(1),
                    new_line: None,
                    text: "export const gone = true;".to_string(),
                }],
            },
        ];

        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        state.memo.borrow_mut().room = Some((1280.0, 800.0));

        // Empty parts refuses to start.
        assert!(!state.start_change_walk(&index, &[], &[]));
        assert!(state.follow.is_none());

        // Start change walk -> WayAt::Change at stop 0.
        assert!(state.start_change_walk(&index, &parts, &[]));
        assert_eq!(state.follow.unwrap().way, WayAt::Change);
        assert_eq!(state.follow.unwrap().stop, 0);
        assert!(state.change.is_some());
        assert_eq!(state.way().unwrap().stops.len(), 2);

        // Scroll long hunk, then step Next resets scroll, step Back returns to 0.
        assert!(state.scroll_follow(3));
        assert_eq!(state.follow.unwrap().scroll, 3);
        assert!(state.step(1));
        assert_eq!(state.follow.unwrap().stop, 1);
        assert_eq!(state.follow.unwrap().scroll, 0);
        assert!(!state.step(1));
        assert!(state.step(-1));
        assert_eq!(state.follow.unwrap().stop, 0);
        assert!(!state.step(-1));

        // end_change_walk clears follow and change and returns true once.
        assert!(state.end_change_walk(false));
        assert!(state.follow.is_none());
        assert!(state.change.is_none());
        assert!(!state.end_change_walk(false));

        // Restart and verify read_again ENDS the change walk (unlike lesson walk).
        assert!(state.start_change_walk(&index, &parts, &[]));
        assert_eq!(state.follow.unwrap().way, WayAt::Change);
        state.read_again(&root, Some(picture));
        assert!(state.follow.is_none(), "read_again must end a change walk");
        assert!(state.change.is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn open_resets_hid_hover_feature_pressed_on_and_tray_grab() {
        let (root_a, pic_a) = sample::explained("open-reset-a", |_| {});
        let (root_b, pic_b) = sample::explained("open-reset-b", |_| {});
        let mut state = PartsState::new();
        state.open(&root_a, Some(pic_a));
        state.hid = Some((
            "uploading-a-video".to_string(),
            "uploading a video".to_string(),
        ));
        state.hover_feature = Some(0);
        state.pressed_on = Some(Target::Feature(0));
        state.tray_grab = Some(12.0);
        state.hover_out.set(Some(100.0));
        state.morph_state.borrow_mut().feature = Some(0);

        state.open(&root_b, Some(pic_b));
        assert_eq!(state.hid, None, "hid must reset across projects");
        assert_eq!(
            state.hover_feature, None,
            "hover_feature must reset across projects"
        );
        assert_eq!(
            state.pressed_on, None,
            "pressed_on must reset across projects"
        );
        assert_eq!(
            state.tray_grab, None,
            "tray_grab must reset across projects"
        );
        assert_eq!(state.hover_out.get(), None);
        assert_eq!(state.morph_state.borrow().feature, None);
    }

    #[test]
    fn switch_exact_closes_block_code_and_clears_edit_and_carry_state() {
        use crate::canvas::parts_edit::{EditKey, FeatureEdit};
        let (root, pic) = sample::explained("switch-exact-clear", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(pic));
        assert!(state.show_by_feature());
        assert!(state.switch_exact());
        assert_eq!(state.by_feature, Some(false));

        // Open a block's code on the exact scene, then switch back to by_feature.
        let code = crate::canvas::parts_tray::BlockCode::of(
            BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            },
            "src/api.ts",
            "export function uploadVideo() {}\n",
            Some(1),
            Some(1),
        );
        state.open_block_code(code);
        assert!(state.block_code_at().is_some());
        assert!(state.switch_exact());
        assert_eq!(state.by_feature, Some(true));
        assert_eq!(
            state.block_code_at(),
            None,
            "switch_exact must close block_code so a stale BlockRef is not left open"
        );
        assert!(state.block_code.is_none());

        // Start carrying a block on by_feature, then switch to exact.
        state.edit_key(EditKey::Tab);
        state.edit_key(EditKey::Right);
        state.edit_key(EditKey::Space);
        assert!(state.edit.carrying());
        assert!(state.carry_base().is_some());
        let original = state.carry_base().unwrap();
        let preview = Rc::new((*original).clone());
        state.carry_shows(preview, false);
        assert!(state.switch_exact());
        assert_eq!(
            state.edit,
            FeatureEdit::default(),
            "switch_exact must clear active edit/carry state"
        );
        assert!(state.carry_base().is_none());
        assert!(state.carry_pictures.is_empty());
        assert!(state.hiding.is_none());
        assert!(Rc::ptr_eq(&state.picture(&root).unwrap(), &original));
    }

    #[test]
    fn parts_camera_tilt_clamps_to_safe_bounds_and_buttons_keep_eight_px_slack() {
        let mut state = PartsState::new();
        let p = |x: f32, y: f32| gpui::point(gpui::px(x), gpui::px(y));

        // Vertical drag clamps tilt to 20..=76 degrees.
        state.press_at(p(200.0, 200.0));
        state.pointer_moved(p(200.0, -2000.0), true);
        assert_eq!(state.camera.tilt, crate::canvas::stack::MIN_TILT);
        state.pointer_moved(p(200.0, 2000.0), true);
        assert_eq!(state.camera.tilt, crate::canvas::stack::MAX_TILT);
        let _ = state.release(p(200.0, 2000.0));

        // Tiny drag (<= 8px) starting on a button stays a button click rather than a camera drag.
        let button_box = Bounds {
            origin: point(100.0, 100.0),
            size: gpui::size(100.0, 40.0),
        };
        {
            let mut memo = state.memo.borrow_mut();
            memo.origin = Some(point(0.0, 0.0));
            memo.hits.push(Hit {
                target: Target::Key(ActionKey::PutHere),
                area: button_box,
                group: 0,
            });
        }
        state.press_at(p(140.0, 120.0));
        assert!(
            !state.pointer_moved(p(145.0, 124.0), true),
            "~6.4px jitter on a button must not turn into a camera drag"
        );
        assert!(matches!(
            state.release(p(145.0, 124.0)),
            PartsClick::Target(Some(Target::Key(ActionKey::PutHere)))
        ));

        // Larger drag (> 8px) still orbits the camera.
        state.press_at(p(140.0, 120.0));
        assert!(state.pointer_moved(p(155.0, 120.0), true));
        assert!(matches!(state.release(p(155.0, 120.0)), PartsClick::Drag));
    }

    #[test]
    fn hybrid_repo_with_desktop_app_and_cli_uses_general_archipelago_not_commands() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let db = std::env::temp_dir().join(format!("und-hybrid-crates-{}.db", std::process::id()));
        und_core::scan(&und_core::ScanOptions {
            root: root.clone(),
            db_path: Some(db.clone()),
            force: true,
        })
        .expect("und crates scan");
        let store = und_core::store::Store::open(&db).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture = PartsPicture::from_store(&index, &store, "und", &root)
            .expect("und builds a PartsPicture");
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }

        assert!(
            picture.commands.is_none(),
            "CLI commands view must not hijack hybrid repo `und` with a GPUI desktop app"
        );
        assert!(
            picture.general,
            "hybrid repo `und` uses the general 2D archipelago"
        );
        assert!(
            picture
                .scene
                .grounds
                .iter()
                .any(|g| g.kind == und_core::parts::PartKind::DesktopApp),
            "desktop app part must be front and center on `und`"
        );
        assert!(
            picture.first_way().is_some(),
            "connected general multi-part repo must expose a clickable tour way (`See what happens`)"
        );
    }

    #[test]
    fn general_archipelago_keeps_ground_labels_clear_of_bottom_buttons_and_offers_tour() {
        use crate::canvas::parts_buttons::button_faults;
        use crate::canvas::parts_frame::{build_frame, DrawOp, FrameInput, PartsColors, Thing};
        use crate::canvas::parts_geom::overlaps;
        use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
        use crate::theme::ThemeTokens;
        use gpui::{size, FontWeight};
        use und_core::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};

        let packages = [
            ("packages/web/src", "web"),
            ("packages/plugin/src", "plugin"),
            ("packages/core/src", "core"),
            ("packages/scripts/src", "scripts"),
            ("packages/settings/src", "settings"),
        ];
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for &(dir, tag) in &packages {
            for i in 0..8 {
                let file_id = format!("{dir}/{tag}_{i}.ts");
                let fn_id = format!("{file_id}#{tag}Run{i}");
                nodes.push(Node {
                    id: file_id.clone(),
                    kind: NodeKind::File,
                    subkind: Some("typescript".to_string()),
                    name: format!("{tag}_{i}.ts"),
                    path: Some(file_id.clone()),
                    start_line: Some(1),
                    end_line: Some(40),
                    parent: None,
                    exported: false,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(40),
                    body_hash: None,
                });
                nodes.push(Node {
                    id: fn_id.clone(),
                    kind: NodeKind::Function,
                    subkind: None,
                    name: format!("{tag}Run{i}"),
                    path: Some(file_id.clone()),
                    start_line: Some(1),
                    end_line: Some(20),
                    parent: Some(file_id.clone()),
                    exported: true,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(20),
                    body_hash: None,
                });
                edges.push(Edge {
                    src: file_id,
                    dst: fn_id,
                    kind: EdgeKind::Contains,
                    confidence: Confidence::Exact,
                    line: Some(1),
                });
            }
        }
        for i in 0..4 {
            for (src_pkg, dst_pkg) in [
                ("packages/web/src/web", "packages/core/src/core"),
                ("packages/plugin/src/plugin", "packages/core/src/core"),
                (
                    "packages/scripts/src/scripts",
                    "packages/settings/src/settings",
                ),
            ] {
                edges.push(Edge {
                    src: format!("{src_pkg}_{i}.ts"),
                    dst: format!("{dst_pkg}_{i}.ts"),
                    kind: EdgeKind::Imports,
                    confidence: Confidence::Exact,
                    line: Some(1),
                });
            }
        }
        let index = GraphIndex::new(Graph {
            nodes,
            edges,
            ..Graph::default()
        });
        let picture = PartsPicture::of_general(&index, &Requests::default(), "monorepo", None)
            .expect("general picture builds");
        assert!(picture.first_way().is_some());

        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let mode = ModeNow {
            offer_back: true,
            ..ModeNow::default()
        };
        for room in [(1100.0, 720.0), (1424.0, 838.0)] {
            let frame = build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, room.0, true),
                },
                &measure,
            );
            let faults = button_faults(&frame.hits, &frame.ops, room, colors.canvas, "monorepo");
            assert!(faults.is_empty(), "button faults: {faults:?}");

            // Both "See what happens" and "What it does" must be present.
            let button_words: Vec<&str> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text,
                        what: Thing::KeyWords(_),
                        ..
                    } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert!(
                button_words.contains(&"See what happens"),
                "expected `See what happens` button, got {button_words:?}"
            );
            assert!(
                button_words.contains(&"What it does"),
                "expected `What it does` button, got {button_words:?}"
            );

            // Collect button boxes and ground label boxes; assert zero overlap.
            let button_boxes: Vec<Bounds<f32>> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Button {
                        drawing,
                        what: Thing::Key(_),
                    } => Some(drawing.ring.bounds),
                    _ => None,
                })
                .collect();
            let ground_boxes: Vec<(usize, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text,
                        at,
                        size: sz,
                        line_height,
                        what: Thing::GroundName(g),
                        ..
                    } => {
                        let w = crate::canvas::parts_frame::Measure::width(
                            &measure,
                            text,
                            *sz,
                            FontWeight::BOLD,
                            false,
                        );
                        Some((
                            *g,
                            Bounds {
                                origin: *at,
                                size: size(w, *line_height),
                            },
                        ))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(ground_boxes.len(), picture.scene.grounds.len());
            for (i, (ga, ba)) in ground_boxes.iter().enumerate() {
                for (gb, bb) in &ground_boxes[i + 1..] {
                    assert!(
                        !overlaps(ba, bb, 0.0),
                        "ground labels {ga} ({ba:?}) and {gb} ({bb:?}) collide at {room:?}"
                    );
                }
                for btn in &button_boxes {
                    assert!(
                        !overlaps(ba, btn, 4.0),
                        "ground label {ga} ({ba:?}) collides with bottom button ({btn:?}) at {room:?}"
                    );
                }
            }
        }
    }
}

/// The kinds of things that light up when pointed at only when a click
/// on them does something (a word always lights the thing it names).
fn inert_kind(target: Target) -> bool {
    matches!(
        target,
        Target::Block(_) | Target::Bridge(_) | Target::Feature(_)
    )
}
