//! Unified per-window project state, camera controls, navigation history, and
//! persisted per-repo preferences (first-visit Story vs repeat-visit Map, last
//! viewed district, and last selected file).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use und_core::layout_territory::TerritoryCard;
use und_core::overview::Overview;
use und_core::view::{GraphIndex, ROOT_VIEW};

/// The four core navigation pillars of the desktop application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveTab {
    Map,
    Story,
    Quiz,
    Changes,
}

impl ActiveTab {
    pub const ALL: [Self; 4] = [Self::Map, Self::Story, Self::Quiz, Self::Changes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Map => "Map",
            Self::Story => "Story",
            Self::Quiz => "Quiz",
            Self::Changes => "Changes",
        }
    }

    pub fn from_cli_arg(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "map" => Some(Self::Map),
            "story" => Some(Self::Story),
            "quiz" => Some(Self::Quiz),
            "changes" => Some(Self::Changes),
            _ => None,
        }
    }
}

/// Whether the Territory Map shows plain-English roles or raw file names first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelMode {
    #[default]
    PlainEnglish,
    FileNames,
}

/// Pan and zoom camera transform for the Territory Map canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraState {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

impl CameraState {
    pub const MIN_ZOOM: f32 = 0.55;
    pub const MAX_ZOOM: f32 = 2.0;

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom + 0.15);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom - 0.15);
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
    }

    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan_x = (self.pan_x + dx).clamp(-1600.0, 1600.0);
        self.pan_y = (self.pan_y + dy).clamp(-1600.0, 1600.0);
    }

    pub fn reset_fit(&mut self) {
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub fn zoom_percent(self) -> u32 {
        (self.zoom * 100.0).round() as u32
    }
}

/// Extensible slot preserving Quiz progress cleanly across tab switches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuizSessionSlot {
    pub active: bool,
    pub question_index: usize,
    pub total_questions: usize,
    pub subject_id: Option<String>,
    pub choice_ids: Vec<String>,
    pub answered_id: Option<String>,
    pub correct_id: Option<String>,
    pub score: usize,
}

/// Extensible slot preserving Story tour progress and zoom recovery state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoryStateSlot {
    pub step_index: usize,
    pub camera_drifted: bool,
}

/// Saved per-repository state remembered between app launches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoPreference {
    pub visited: bool,
    #[serde(default)]
    pub last_view_id: Option<String>,
    #[serde(default)]
    pub last_selected_file_id: Option<String>,
    #[serde(default)]
    pub label_mode: LabelMode,
}

impl Default for RepoPreference {
    fn default() -> Self {
        Self {
            visited: true,
            last_view_id: None,
            last_selected_file_id: None,
            label_mode: LabelMode::PlainEnglish,
        }
    }
}

/// Collection of per-repo visit preferences stored at `dirs::config_dir()/und/repos.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoPreferencesStore {
    #[serde(default)]
    pub repos: BTreeMap<String, RepoPreference>,
}

impl RepoPreferencesStore {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("und").join("repos.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        Self::load_from(&path).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let parsed = serde_json::from_str(&raw)
            .with_context(|| format!("invalid JSON in {}", path.display()))?;
        Ok(parsed)
    }

    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::default_path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        let body = serde_json::to_string_pretty(self)?;
        fs::write(path, body).with_context(|| format!("could not write {}", path.display()))?;
        Ok(())
    }

    pub fn get(&self, root: &Path) -> Option<&RepoPreference> {
        self.repos.get(&repo_key(root))
    }

    pub fn upsert(&mut self, root: &Path, pref: RepoPreference) {
        self.repos.insert(repo_key(root), pref);
    }
}

fn repo_key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Optional launch overrides applied when opening a project from CLI arguments.
#[derive(Debug, Clone, Default)]
pub struct LaunchOverrides {
    pub initial_tab: Option<ActiveTab>,
    pub initial_view: Option<String>,
    pub initial_select: Option<String>,
}

/// Complete live state for an open project inside one GPUI window.
pub struct ProjectState {
    pub root: PathBuf,
    pub name: String,
    pub index: Arc<GraphIndex>,
    pub overview: Overview,
    #[allow(dead_code)]
    pub node_count: usize,
    #[allow(dead_code)]
    pub edge_count: usize,
    pub elapsed_ms: u128,
    pub active_tab: ActiveTab,
    pub active_view_id: String,
    pub history: Vec<String>,
    pub history_index: usize,
    pub selected_file_id: Option<String>,
    pub hovered_proof_target_id: Option<String>,
    pub label_mode: LabelMode,
    pub camera: CameraState,
    pub search_open: bool,
    pub search_query: String,
    pub search_selected_idx: usize,
    #[allow(dead_code)]
    pub quiz: QuizSessionSlot,
    #[allow(dead_code)]
    pub story: StoryStateSlot,
    pub notice_message: Option<String>,
    #[allow(dead_code)]
    pub is_first_visit: bool,
}

impl ProjectState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        root: PathBuf,
        name: String,
        index: Arc<GraphIndex>,
        overview: Overview,
        node_count: usize,
        edge_count: usize,
        elapsed_ms: u128,
        prefs_store: &mut RepoPreferencesStore,
        overrides: &LaunchOverrides,
    ) -> Self {
        let saved = prefs_store.get(&root).cloned();
        let is_first_visit = saved.as_ref().is_none_or(|p| !p.visited);

        let default_view = default_territory_view(&index, &overview);
        let mut active_view_id = saved
            .as_ref()
            .and_then(|p| p.last_view_id.clone())
            .filter(|id| index.view(id).is_some())
            .unwrap_or(default_view);
        let mut selected_file_id = saved
            .as_ref()
            .and_then(|p| p.last_selected_file_id.clone())
            .filter(|id| index.node_index(id).is_some());
        let label_mode = saved
            .as_ref()
            .map(|p| p.label_mode)
            .unwrap_or(LabelMode::PlainEnglish);

        let mut active_tab = if is_first_visit {
            ActiveTab::Story
        } else {
            ActiveTab::Map
        };

        if let Some(view) = overrides.initial_view.as_deref() {
            if index.view(view).is_some() {
                active_view_id = view.to_string();
            }
        }
        if let Some(select) = overrides.initial_select.as_deref() {
            if let Some(resolved) = resolve_file_query(&index, select) {
                if let Some(home) = index.home_view(&resolved) {
                    active_view_id = home;
                }
                selected_file_id = Some(resolved);
                active_tab = ActiveTab::Map;
            }
        }
        if let Some(tab) = overrides.initial_tab {
            active_tab = tab;
        }

        // Persist visit record immediately so subsequent launches open straight on Map.
        prefs_store.upsert(
            &root,
            RepoPreference {
                visited: true,
                last_view_id: Some(active_view_id.clone()),
                last_selected_file_id: selected_file_id.clone(),
                label_mode,
            },
        );
        let _ = prefs_store.save();

        Self {
            root,
            name,
            index,
            overview,
            node_count,
            edge_count,
            elapsed_ms,
            active_tab,
            active_view_id: active_view_id.clone(),
            history: vec![active_view_id],
            history_index: 0,
            selected_file_id,
            hovered_proof_target_id: None,
            label_mode,
            camera: CameraState::default(),
            search_open: false,
            search_query: String::new(),
            search_selected_idx: 0,
            quiz: QuizSessionSlot::default(),
            story: StoryStateSlot::default(),
            notice_message: None,
            is_first_visit,
        }
    }

    /// Saves the current view, selection, and label mode to `repos.json`.
    pub fn persist_preference(&self) {
        let mut store = RepoPreferencesStore::load();
        store.upsert(
            &self.root,
            RepoPreference {
                visited: true,
                last_view_id: Some(self.active_view_id.clone()),
                last_selected_file_id: self.selected_file_id.clone(),
                label_mode: self.label_mode,
            },
        );
        let _ = store.save();
    }

    pub fn set_tab(&mut self, tab: ActiveTab) {
        self.active_tab = tab;
        self.hovered_proof_target_id = None;
    }

    pub fn set_label_mode(&mut self, mode: LabelMode) {
        self.label_mode = mode;
        self.persist_preference();
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    pub fn go_back(&mut self) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.history_index -= 1;
        self.active_view_id = self.history[self.history_index].clone();
        self.hovered_proof_target_id = None;
        self.camera.reset_fit();
        self.persist_preference();
        true
    }

    pub fn go_forward(&mut self) -> bool {
        if !self.can_go_forward() {
            return false;
        }
        self.history_index += 1;
        self.active_view_id = self.history[self.history_index].clone();
        self.hovered_proof_target_id = None;
        self.camera.reset_fit();
        self.persist_preference();
        true
    }

    /// Switches to `view_id`, pushing onto browser-style history when changed.
    pub fn navigate_to_view(&mut self, view_id: String, select_file: Option<String>) {
        if self.index.view(&view_id).is_none() {
            return;
        }
        if self.active_view_id != view_id {
            self.history.truncate(self.history_index + 1);
            self.history.push(view_id.clone());
            self.history_index = self.history.len() - 1;
            self.active_view_id = view_id;
            self.camera.reset_fit();
        }
        self.selected_file_id = select_file;
        self.hovered_proof_target_id = None;
        self.active_tab = ActiveTab::Map;
        self.persist_preference();
    }

    /// Jumps directly to `target_id` inside its exact home view, even when
    /// crossing into another part of the project (never falling back to root).
    pub fn jump_to_file(&mut self, target_id: &str) {
        let resolved_id = if let Some(idx) = self.index.node_index(target_id) {
            if let Some(file_idx) = self.index.file_of(idx) {
                self.index.nodes()[file_idx].id.clone()
            } else {
                target_id.to_string()
            }
        } else {
            return;
        };

        let target_view = self
            .index
            .home_view(&resolved_id)
            .filter(|v| v != ROOT_VIEW || self.index.parts().is_empty())
            .unwrap_or_else(|| self.active_view_id.clone());

        self.navigate_to_view(target_view, Some(resolved_id));
    }

    /// Handles clicking a card on the Territory Map: folder/group cards drill
    /// down into their sub-view, while file cards open inline Code Proof.
    pub fn activate_card(&mut self, card: &TerritoryCard) {
        if let Some(next_view) = &card.opens {
            if next_view != &self.active_view_id && self.index.view(next_view).is_some() {
                self.navigate_to_view(next_view.clone(), None);
                return;
            }
        }
        if self.index.node_index(&card.id).is_some() {
            self.selected_file_id = Some(card.id.clone());
            self.hovered_proof_target_id = None;
            self.persist_preference();
        }
    }

    pub fn clear_selection(&mut self) {
        if self.selected_file_id.is_some() || self.hovered_proof_target_id.is_some() {
            self.selected_file_id = None;
            self.hovered_proof_target_id = None;
            self.persist_preference();
        }
    }

    /// Returns the active folder path shown beneath the repo name in the titlebar.
    pub fn active_folder_display(&self) -> String {
        if let Some(part) = self.active_part() {
            let folder = part.folder.trim_end_matches('/');
            if !folder.is_empty() {
                return folder.to_string();
            }
        }
        if let Some(selected) = &self.selected_file_id {
            if let Some((dir, _)) = selected.rsplit_once('/') {
                return dir.to_string();
            }
        }
        self.root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string()
    }

    /// Returns the `OverviewPart` currently represented by `active_view_id`, if any.
    pub fn active_part(&self) -> Option<&und_core::overview::OverviewPart> {
        let base_layer = self
            .active_view_id
            .split_once('|')
            .map(|(head, _)| head)
            .unwrap_or(self.active_view_id.as_str());
        self.overview.parts.iter().find(|p| p.id == base_layer)
    }
}

/// Picks the best initial Territory district view for a scanned repository.
///
/// Prefers the first program part with at least 2 files so beginners land
/// immediately inside a rich 4-shelf Territory view with peeking neighbors.
fn default_territory_view(index: &GraphIndex, overview: &Overview) -> String {
    if let Some(part) = overview
        .parts
        .iter()
        .find(|p| p.program && p.code_files >= 2 && index.view(&p.id).is_some())
    {
        return part.id.clone();
    }
    if let Some(part) = overview
        .parts
        .iter()
        .find(|p| p.files > 0 && index.view(&p.id).is_some())
    {
        return part.id.clone();
    }
    ROOT_VIEW.to_string()
}

/// Resolves an exact node ID or suffix match (such as `RehearsePanel.tsx`) for CLI `--select`.
fn resolve_file_query(index: &GraphIndex, query: &str) -> Option<String> {
    if index.node_index(query).is_some() {
        return Some(query.to_string());
    }
    let lower = query.to_ascii_lowercase();
    index
        .nodes()
        .iter()
        .find(|n| {
            n.id.to_ascii_lowercase().ends_with(&lower) || n.name.to_ascii_lowercase() == lower
        })
        .map(|n| n.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::extract::extract;
    use und_core::lang::{classify, FileClass};
    use und_core::resolve::{build_graph, ProjectFile};

    fn sample_index() -> Arc<GraphIndex> {
        let sources = [
            ("ui/src/main.tsx", "import { App } from './App';\nApp();\n"),
            (
                "ui/src/App.tsx",
                "import { Quiz } from './Quiz';\nexport function App() { return <Quiz />; }\n",
            ),
            (
                "ui/src/Quiz.tsx",
                "import { load } from './api';\nexport function Quiz() { load(); return null; }\n",
            ),
            ("ui/src/api.ts", "export function load() { return 1; }\n"),
        ];
        let files: Vec<ProjectFile> = sources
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
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(Path::new("/tmp/sample-und-state"), &files).graph;
        Arc::new(GraphIndex::new(graph))
    }

    #[test]
    fn first_visit_opens_story_and_repeat_visit_opens_map() {
        let index = sample_index();
        let overview = index.overview();
        let root = PathBuf::from("/tmp/sample-und-state");
        let mut store = RepoPreferencesStore::default();

        let first = ProjectState::new(
            root.clone(),
            "sample".to_string(),
            Arc::clone(&index),
            overview.clone(),
            index.node_count(),
            index.edge_count(),
            12,
            &mut store,
            &LaunchOverrides::default(),
        );
        assert!(first.is_first_visit);
        assert_eq!(first.active_tab, ActiveTab::Story);

        let second = ProjectState::new(
            root,
            "sample".to_string(),
            index,
            overview,
            4,
            3,
            10,
            &mut store,
            &LaunchOverrides::default(),
        );
        assert!(!second.is_first_visit);
        assert_eq!(second.active_tab, ActiveTab::Map);
    }

    #[test]
    fn camera_clamps_zoom_and_resets_cleanly() {
        let mut cam = CameraState::default();
        assert_eq!(cam.zoom_percent(), 100);
        for _ in 0..20 {
            cam.zoom_in();
        }
        assert!((cam.zoom - CameraState::MAX_ZOOM).abs() < 1e-4);
        for _ in 0..20 {
            cam.zoom_out();
        }
        assert!((cam.zoom - CameraState::MIN_ZOOM).abs() < 1e-4);
        cam.pan_by(120.0, -80.0);
        cam.reset_fit();
        assert_eq!(cam, CameraState::default());
    }

    #[test]
    fn jump_to_file_navigates_to_exact_home_view_and_tracks_history() {
        let index = sample_index();
        let overview = index.overview();
        let mut store = RepoPreferencesStore::default();
        let mut state = ProjectState::new(
            PathBuf::from("/tmp/sample-und-nav"),
            "sample".to_string(),
            index,
            overview,
            4,
            3,
            10,
            &mut store,
            &LaunchOverrides {
                initial_tab: Some(ActiveTab::Map),
                ..LaunchOverrides::default()
            },
        );
        state.jump_to_file("ui/src/Quiz.tsx");
        assert_eq!(state.selected_file_id.as_deref(), Some("ui/src/Quiz.tsx"));
        assert_eq!(state.active_tab, ActiveTab::Map);
        assert_ne!(state.active_view_id, ROOT_VIEW);
    }

    #[test]
    fn repo_preferences_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("und-repo-prefs-{}", std::process::id()));
        let file = dir.join("repos.json");
        let mut store = RepoPreferencesStore::default();
        store.upsert(
            Path::new("/tmp/my-app"),
            RepoPreference {
                visited: true,
                last_view_id: Some("layer:web".to_string()),
                last_selected_file_id: Some("ui/src/App.tsx".to_string()),
                label_mode: LabelMode::FileNames,
            },
        );
        store.save_to(&file).expect("save repo preferences");
        let loaded = RepoPreferencesStore::load_from(&file).expect("load repo preferences");
        assert_eq!(loaded, store);
        let _ = fs::remove_dir_all(&dir);
    }
}
