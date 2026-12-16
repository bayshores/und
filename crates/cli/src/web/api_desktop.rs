//! 1:1 Desktop parity JSON API endpoints for `und web`:
//! Settings & Themes, Syntax-Highlighted Files + Line Glosses, Pins, Pack
//! ("Change something"), Story Tour, Quiz, Explain/Make-Yours, Lights On,
//! Catch-Up, Screenshots, Cmd+K Search, and External Editor opening.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use anyhow::Result;
use serde_json::{json, Value};
use und_core::agents;
use und_core::catchup::Understood;
use und_core::lights;
use und_core::model::NodeKind;
use und_core::pack::PackOptions;
use und_core::pins::Pins;
use und_core::plain;
use und_core::requests::Requests;
use und_core::screens::{self, Shelf};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::voice::Voice;
use und_scene::sound::Loudness;
use und_scene::syntax::highlight_source;
use und_scene::theme::{
    AgentChoice, AppSettings, EditorPreference, ThemeId, ThemeMode, ThemeTokens,
};
use und_scene::theme_import::import_theme_bytes;

/// Formats a `0xRRGGBB` u32 as `#RRGGBB`.
pub fn hex_rgb(c: u32) -> String {
    format!("#{:06x}", c & 0xFFFFFF)
}

/// Formats a `0xRRGGBBAA` u32 as `rgba(r,g,b,a)`.
pub fn css_rgba(c: u32) -> String {
    let r = (c >> 24) & 0xFF;
    let g = (c >> 16) & 0xFF;
    let b = (c >> 8) & 0xFF;
    let a = (c & 0xFF) as f32 / 255.0;
    format!("rgba({r},{g},{b},{a:.4})")
}

/// Serializes `ThemeTokens` with ready-to-apply CSS variables for the Web UI.
pub fn theme_to_json(t: &ThemeTokens) -> Value {
    let mut css = serde_json::Map::new();
    for (k, v) in [
        ("--window-bg", css_rgba(t.window_bg)),
        ("--window-bg-opaque", hex_rgb(t.window_bg_opaque)),
        ("--window-border", css_rgba(t.window_border)),
        ("--canvas-bg", hex_rgb(t.canvas_bg)),
        ("--canvas-dot", css_rgba(t.canvas_dot)),
        ("--surface-primary", hex_rgb(t.surface_primary)),
        ("--surface-sheet", hex_rgb(t.surface_sheet)),
        ("--surface-elevated", hex_rgb(t.surface_elevated)),
        ("--surface-code", hex_rgb(t.surface_code)),
        ("--popover-bg", hex_rgb(t.popover_bg)),
        ("--control-bg", css_rgba(t.control_bg)),
        ("--control-active-bg", css_rgba(t.control_active_bg)),
        ("--control-hover-bg", css_rgba(t.control_hover_bg)),
        ("--border-subtle", css_rgba(t.border_subtle)),
        ("--border-strong", css_rgba(t.border_strong)),
        ("--text-primary", hex_rgb(t.text_primary)),
        ("--text-secondary", hex_rgb(t.text_secondary)),
        ("--text-muted", hex_rgb(t.text_muted)),
        ("--accent-primary", hex_rgb(t.accent_primary)),
        ("--accent-incoming", hex_rgb(t.accent_incoming)),
        ("--accent-outgoing", hex_rgb(t.accent_outgoing)),
        ("--accent-success", hex_rgb(t.accent_success)),
        ("--accent-danger", hex_rgb(t.accent_danger)),
        ("--accent-web-app", hex_rgb(t.accent_web_app)),
        ("--accent-server", hex_rgb(t.accent_server)),
        ("--accent-bridge", hex_rgb(t.accent_bridge)),
        ("--accent-warning", hex_rgb(t.accent_warning)),
        ("--accent-claim", hex_rgb(t.accent_claim)),
        ("--primary-cta-bg", hex_rgb(t.primary_cta_bg)),
        ("--primary-cta-text", hex_rgb(t.primary_cta_text)),
        ("--syntax-keyword", hex_rgb(t.syntax_keyword)),
        ("--syntax-string", hex_rgb(t.syntax_string)),
        ("--syntax-function", hex_rgb(t.syntax_function)),
        ("--syntax-type", hex_rgb(t.syntax_type)),
        ("--syntax-comment", hex_rgb(t.syntax_comment)),
        ("--syntax-code", hex_rgb(t.syntax_code)),
    ] {
        css.insert(k.to_string(), Value::String(v));
    }

    json!({
        "id": t.id,
        "name": t.name,
        "mode": t.mode,
        "is_builtin": t.is_builtin,
        "swatch": {
            "bg": hex_rgb(t.swatch_bg),
            "fg": hex_rgb(t.swatch_fg),
            "chip": hex_rgb(t.swatch_chip_bg),
            "bar": hex_rgb(t.swatch_bar_bg),
            "dots": t.palette_dots.iter().map(|&c| hex_rgb(c)).collect::<Vec<_>>(),
        },
        "css": Value::Object(css),
    })
}

/// `GET /api/settings` — returns shared Desktop/Web settings + all 6 built-in & imported themes + installed coding agents.
pub fn handle_get_settings(system_mode: ThemeMode) -> Value {
    let settings = AppSettings::load();
    let active = settings.resolve_theme(system_mode);
    let mut all_themes: Vec<Value> = ThemeId::builtin_light()
        .iter()
        .chain(ThemeId::builtin_dark().iter())
        .filter_map(ThemeTokens::builtin)
        .map(|t| theme_to_json(&t))
        .collect();
    for imported in &settings.imported_themes {
        all_themes.push(theme_to_json(imported));
    }

    let found_agents: Vec<Value> = agents::detect_in(&agents::search_dirs())
        .into_iter()
        .map(|f| {
            json!({
                "id": f.agent.id,
                "name": f.agent.name,
                "path": f.path.display().to_string(),
                "version": f.version,
            })
        })
        .collect();

    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "settings": {
            "light_theme": settings.light_theme,
            "dark_theme": settings.dark_theme,
            "mode_override": settings.mode_override,
            "editor": settings.editor,
            "less_motion": settings.less_motion,
            "sounds": settings.sounds,
            "sound_loudness": settings.sound_loudness,
            "agent": settings.agent,
            "spend": settings.spend,
            "last_agent": settings.last_agent,
        },
        "active_theme": theme_to_json(&active),
        "themes": all_themes,
        "editors": EditorPreference::ALL.iter().map(|e| json!({
            "id": e,
            "label": e.label(),
        })).collect::<Vec<_>>(),
        "loudness_options": Loudness::ALL.iter().map(|l| json!({
            "id": l,
            "label": l.word(),
            "gain": l.gain(),
        })).collect::<Vec<_>>(),
        "installed_agents": found_agents,
    })
}

/// `POST /api/settings` — updates and persists shared `settings.json`.
pub fn handle_update_settings(body: &Value, system_mode: ThemeMode) -> Result<Value> {
    let mut settings = AppSettings::load();

    if let Some(id_val) = body.get("select_theme") {
        if let Ok(id) = serde_json::from_value::<ThemeId>(id_val.clone()) {
            let mode = body
                .get("mode")
                .and_then(|v| serde_json::from_value::<ThemeMode>(v.clone()).ok())
                .or_else(|| settings.find_theme(&id).map(|t| t.mode))
                .unwrap_or(system_mode);
            settings.select_theme(id, mode);
        }
    }
    if body.get("follow_system").and_then(Value::as_bool) == Some(true) {
        settings.mode_override = None;
    }
    if let Some(v) = body.get("less_motion").and_then(Value::as_bool) {
        settings.less_motion = v;
    }
    if let Some(v) = body.get("sounds").and_then(Value::as_bool) {
        settings.sounds = v;
    }
    if let Some(l_val) = body.get("sound_loudness") {
        if let Ok(l) = serde_json::from_value::<Loudness>(l_val.clone()) {
            settings.sound_loudness = l;
        }
    }
    if let Some(ed_val) = body.get("editor") {
        if let Ok(ed) = serde_json::from_value::<EditorPreference>(ed_val.clone()) {
            settings.editor = ed;
        }
    }

    settings.save()?;
    Ok(handle_get_settings(system_mode))
}

/// `POST /api/settings/theme/import` — imports Ghostty, Zed JSON, or iTerm2 `.itermcolors`.
pub fn handle_import_theme(body: &Value, system_mode: ThemeMode) -> Result<Value> {
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Imported theme");
    let ext = body.get("extension").and_then(Value::as_str);
    let content = body
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing theme content"))?;
    let imported = import_theme_bytes(name, ext, content.as_bytes())?;
    let mut settings = AppSettings::load();
    settings.add_and_select_imported(imported);
    settings.save()?;
    Ok(handle_get_settings(system_mode))
}

/// `GET /api/file/highlighted?path=...` — tree-sitter syntax tokens + plain-English line glosses + pinned state.
pub fn handle_file_highlighted(
    root: &Path,
    db_path: Option<&Path>,
    index: &GraphIndex,
    rel_path: &str,
) -> Result<Value> {
    let full = root.join(rel_path);
    let source = std::fs::read_to_string(&full)?;
    let doc = highlight_source(rel_path, &source);

    let file_idx = index
        .nodes()
        .iter()
        .position(|n| n.kind == NodeKind::File && n.path.as_deref() == Some(rel_path));
    let glosses: HashMap<u32, String> = file_idx
        .map(|idx| {
            plain::line_glosses(index, idx, &source)
                .into_iter()
                .map(|g| (g.line, g.text))
                .collect()
        })
        .unwrap_or_default();

    let pins = Pins::load_for(root, db_path).unwrap_or_default();
    let pinned = pins.contains(rel_path);

    let role = file_idx
        .map(|idx| plain::plain_role_for_file(&index.nodes()[idx]))
        .unwrap_or_default();
    let summary = file_idx
        .map(|idx| plain::plain_summary_for_file(&index.nodes()[idx]))
        .unwrap_or_default();

    let lines: Vec<Value> = doc
        .lines
        .into_iter()
        .map(|l| {
            let gloss = glosses.get(&l.line_number).cloned();
            let spans: Vec<Value> = l
                .spans
                .into_iter()
                .map(|(r, tok)| json!([r.start, r.end, tok]))
                .collect();
            json!({
                "line": l.line_number,
                "text": l.text,
                "spans": spans,
                "gloss": gloss,
            })
        })
        .collect();

    Ok(json!({
        "path": rel_path,
        "role": role,
        "summary": summary,
        "pinned": pinned,
        "lines": lines,
    }))
}

/// `GET /api/pins` and `POST /api/pins` — list, pin, or unpin files for agents.
pub fn handle_pins(root: &Path, db_path: Option<&Path>, body: Option<&Value>) -> Result<Value> {
    let mut pins = Pins::load_for(root, db_path).unwrap_or_default();
    if let Some(b) = body {
        if let Some(path) = b.get("path").and_then(Value::as_str) {
            let action = b.get("action").and_then(Value::as_str).unwrap_or("toggle");
            match action {
                "add" => {
                    pins.add(path);
                }
                "remove" => {
                    pins.remove(path);
                }
                _ => {
                    if pins.contains(path) {
                        pins.remove(path);
                    } else {
                        pins.add(path);
                    }
                }
            }
            pins.save_for(root, db_path)?;
        }
    }
    Ok(json!({
        "pins": pins.list(),
    }))
}

/// `GET /api/pack?q=...` — "Change something" live highlight on the 3D map.
pub fn handle_pack(root: &Path, db_path: Option<&Path>, index: &GraphIndex, query: &str) -> Value {
    let pins = Pins::load_for(root, db_path).unwrap_or_default();
    let opts = PackOptions {
        max_files: 12,
        pinned: pins.list(),
    };
    let pack = index.pack(query, &[], &opts);
    serde_json::to_value(&pack).unwrap_or_else(|_| json!({ "files": [] }))
}

/// `GET /api/story` — 6-step guided tour (`und_core::tour`) + spoken summary.
pub fn handle_story(index: &GraphIndex) -> Value {
    let tour = index.generated_tour_in(Voice::Spoken);
    let nodes = index.nodes();
    let steps: Vec<Value> = tour
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let file_path = s
                .node
                .as_deref()
                .and_then(|id| index.node_index(id))
                .and_then(|idx| nodes.get(idx))
                .and_then(|n| n.path.clone());
            json!({
                "index": i,
                "title": s.title,
                "text": s.text,
                "why": s.why,
                "node": s.node,
                "file": file_path,
                "view": s.view,
                "page": s.page,
            })
        })
        .collect();
    json!({
        "source": tour.source,
        "steps": steps,
        "explain": tour.explain,
    })
}

/// `GET /api/quiz` — parser-grounded quiz questions (`und_core::rehearse`) with file targets for 3D A/B/C/D badges.
pub fn handle_quiz(index: &GraphIndex, seed: u64) -> Value {
    let no_override = |_path: &str| -> Option<String> { None };
    let questions = index.rehearse_distinct_files(6, seed, &no_override);
    let nodes = index.nodes();
    let letters = ["A", "B", "C", "D"];
    let qs: Vec<Value> = questions
        .iter()
        .enumerate()
        .map(|(qi, q)| {
            let subject_file = index
                .node_index(&q.node)
                .and_then(|idx| nodes.get(idx))
                .and_then(|n| n.path.clone());
            let choices: Vec<Value> = q
                .choices
                .iter()
                .enumerate()
                .map(|(ci, ch)| {
                    json!({
                        "index": ci,
                        "letter": letters.get(ci).copied().unwrap_or("?"),
                        "label": ch.label,
                        "node": ch.id,
                        "file": ch.file.clone().unwrap_or_default(),
                    })
                })
                .collect();
            json!({
                "index": qi,
                "kind": q.kind,
                "prompt": q.prompt,
                "choices": choices,
                "answer": q.answer,
                "explanation": q.explanation,
                "node": q.node,
                "file": subject_file,
                "view": q.view,
            })
        })
        .collect();
    json!({
        "seed": seed,
        "questions": qs,
    })
}

/// `GET /api/explain/status` — returns saved features, cost estimate, and installed agents.
pub fn handle_explain_status(root: &Path, db_path: Option<&Path>, index: &GraphIndex) -> Value {
    let db = db_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| root.join(".und").join("graph.db"));
    let explained = Store::open(&db)
        .ok()
        .and_then(|s| s.explained().ok().flatten());
    let features: Vec<Value> = explained
        .as_ref()
        .map(|exp| {
            exp.features
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let hidden =
                        !exp.recipe.show.is_empty() && !exp.recipe.show.iter().any(|k| k == &f.key);
                    json!({
                        "index": i,
                        "key": f.key,
                        "name": f.name,
                        "summary": f.body.notes.first().map(|n| n.text.as_str()).unwrap_or(""),
                        "hidden": hidden,
                        "functions": f.body.functions.len(),
                        "way_steps": f.body.way.len(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let installed: Vec<Value> = agents::detect_in(&agents::search_dirs())
        .into_iter()
        .map(|f| json!({ "id": f.agent.id, "name": f.agent.name, "version": f.version }))
        .collect();

    let file_count = index
        .nodes()
        .iter()
        .filter(|n| n.kind == NodeKind::File)
        .count();

    json!({
        "has_explained": explained.is_some(),
        "arrangement": explained.as_ref().map(|e| format!("{:?}", e.recipe.arrangement).to_lowercase()).unwrap_or_else(|| "strips".into()),
        "features": features,
        "file_count": file_count,
        "estimated_tokens": (file_count * 420).max(1200),
        "installed_agents": installed,
    })
}

/// `GET /api/lights` — returns Lights On progress & spoken summary paragraph.
pub fn handle_lights(root: &Path, db_path: Option<&Path>, index: &GraphIndex) -> Value {
    let db = db_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| root.join(".und").join("graph.db"));
    let Ok(store) = Store::open(&db) else {
        return json!({ "available": false, "features": [], "spoken": "" });
    };
    let Ok(Some(explained)) = store.explained() else {
        return json!({ "available": false, "features": [], "spoken": "" });
    };
    let requests = Requests::default();
    let trail_events = und_core::trail::Trail::of_project(root)
        .ok()
        .flatten()
        .and_then(|t| t.recent(64).ok())
        .unwrap_or_default();
    let understood = Understood::load(root).unwrap_or_default();
    let report = lights::lights(index, &requests, &explained, &understood, &trail_events);
    let spoken_para = lights::say_out_loud(index, &explained, &report, &understood);
    let spoken = spoken_para
        .pieces
        .iter()
        .map(|p| p.text.as_str())
        .collect::<Vec<_>>()
        .join("");

    let items: Vec<Value> = explained
        .features
        .iter()
        .enumerate()
        .map(|(i, fe)| {
            let is_lit = report.lit_features.iter().any(|k| k == &fe.key);
            let said = understood
                .explanations
                .get(&fe.key)
                .map(|e| e.sentence.clone());
            json!({
                "index": i,
                "key": fe.key,
                "name": fe.name,
                "state": if is_lit { "lit" } else { "unlit" },
                "said": said,
                "minutes": lights::minutes_for(fe.body.way.len().max(1)),
            })
        })
        .collect();

    json!({
        "available": true,
        "lit_count": report.lit_features.len(),
        "total_count": explained.features.len(),
        "features": items,
        "spoken": spoken,
    })
}

/// `POST /api/lights/mark` — saves the user's own-words explanation for a feature in `.und/understood.json`.
pub fn handle_lights_mark(
    root: &Path,
    db_path: Option<&Path>,
    index: &GraphIndex,
    body: &Value,
) -> Result<Value> {
    let feature_index = body
        .get("feature_index")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("missing feature_index"))? as usize;
    let said = body
        .get("said")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let db = db_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| root.join(".und").join("graph.db"));
    let store = Store::open(&db)?;
    let explained = store
        .explained()?
        .ok_or_else(|| anyhow::anyhow!("project has not been explained yet"))?;
    let feat = explained
        .features
        .get(feature_index)
        .ok_or_else(|| anyhow::anyhow!("feature index out of range"))?;
    let hashes = lights::hashes_of(index, feat);
    let mut understood = Understood::load(root).unwrap_or_default();
    let _ = understood.explain(&feat.key, &said, hashes);
    understood.save(root)?;
    Ok(handle_lights(root, db_path, index))
}

/// `GET /api/catchup` — "While you were away" walkthrough + 3-question check + recent trail sessions.
pub fn handle_catchup(root: &Path, index: &GraphIndex) -> Value {
    let understood = Understood::load(root).unwrap_or_default();
    let trail_sessions = und_core::trail::Trail::of_project(root)
        .ok()
        .flatten()
        .and_then(|t| t.sessions().ok())
        .unwrap_or_default();
    let trail_events = und_core::trail::Trail::of_project(root)
        .ok()
        .flatten()
        .and_then(|t| t.recent(24).ok())
        .unwrap_or_default();

    let edited_files: Vec<String> = trail_events
        .iter()
        .filter(|e| e.kind.as_str() == "edit")
        .filter_map(|e| e.path.clone())
        .collect();

    let no_override = |_path: &str| -> Option<String> { None };
    let questions: Vec<und_core::rehearse::Question> = if !edited_files.is_empty() {
        index
            .rehearse_about(&edited_files, 3, 42, &no_override)
            .into_iter()
            .map(|(q, _)| q)
            .collect()
    } else {
        index.rehearse_distinct_files(3, 42, &no_override)
    };

    json!({
        "sessions": trail_sessions,
        "recent_events": trail_events,
        "edited_files": edited_files,
        "understood_count": understood.known.len() + understood.explanations.len(),
        "questions": questions,
    })
}

/// `GET /api/screenshots` — lists attached screenshots from the shared shelf.
pub fn handle_list_screenshots(root: &Path, db_path: Option<&Path>) -> Value {
    let db = db_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| root.join(".und").join("graph.db"));
    let Ok(store) = Store::open(&db) else {
        return json!({ "screens": [] });
    };
    let Ok(shelf) = Shelf::person() else {
        return json!({ "screens": [] });
    };
    let list = screens::list(&store, &shelf).unwrap_or_default();
    let items: Vec<Value> = list
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "label": s.label,
                "file": s.file,
                "symbol": s.function,
                "url": format!("/api/screenshots/file/{}", s.id),
            })
        })
        .collect();
    json!({ "screens": items })
}

/// `GET /api/search?q=...` — `Cmd+K` fast fuzzy search across files and symbols.
pub fn handle_search(index: &GraphIndex, query: &str) -> Value {
    let q = query.trim().to_ascii_lowercase();
    let mut results: Vec<(i32, Value)> = Vec::new();
    for node in index.nodes() {
        if !matches!(
            node.kind,
            NodeKind::File | NodeKind::Function | NodeKind::Class
        ) {
            continue;
        }
        let path = node.path.as_deref().unwrap_or("");
        let name_l = node.name.to_ascii_lowercase();
        let path_l = path.to_ascii_lowercase();

        let score = if q.is_empty() {
            if node.kind == NodeKind::File {
                10
            } else {
                5
            }
        } else if name_l == q {
            100
        } else if name_l.starts_with(&q) {
            80
        } else if name_l.contains(&q) {
            60
        } else if path_l.contains(&q) {
            40
        } else {
            continue;
        };

        results.push((
            score,
            json!({
                "id": node.id,
                "kind": format!("{:?}", node.kind).to_lowercase(),
                "name": node.name,
                "path": path,
                "line": node.start_line.unwrap_or(1),
            }),
        ));
    }
    results.sort_by(|a, b| b.0.cmp(&a.0));
    results.truncate(40);
    json!({
        "query": query,
        "results": results.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
    })
}

/// `POST /api/editor/open` — opens `file:line` in the user's configured external editor (Cursor/Zed/VS Code/System Default).
pub fn handle_open_in_editor(root: &Path, body: &Value) -> Result<Value> {
    let rel = body
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing path"))?;
    let line = body.get("line").and_then(Value::as_u64).unwrap_or(1);
    let full = root.join(rel);
    if !full.exists() {
        anyhow::bail!("file does not exist: {}", rel);
    }

    let settings = AppSettings::load();
    let target = format!("{}:{line}", full.display());

    let launched = match settings.editor {
        EditorPreference::Cursor => spawn_editor("cursor", &["-g", &target]),
        EditorPreference::Zed => spawn_editor("zed", &[&target]),
        EditorPreference::VsCode => spawn_editor("code", &["-g", &target]),
        EditorPreference::SystemDefault => open_system_default(&full),
        EditorPreference::Auto => spawn_editor("cursor", &["-g", &target])
            .or_else(|_| spawn_editor("zed", &[&target]))
            .or_else(|_| spawn_editor("code", &["-g", &target]))
            .or_else(|_| open_system_default(&full)),
    };

    launched?;
    Ok(json!({ "ok": true, "path": rel, "line": line }))
}

/// `GET /api/session` — active project metadata, folder subtitle, agent snapshot, and motion preference.
pub fn handle_session(
    root: Option<&Path>,
    project_name: Option<&str>,
    explained: Option<&und_core::explain::Explained>,
) -> Value {
    let settings = AppSettings::load();
    let (agent_id, agent_name) = match &settings.agent {
        AgentChoice::Off => ("off".to_string(), "Off".to_string()),
        AgentChoice::Known(id) => {
            let name = agents::KNOWN
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.name.to_string())
                .unwrap_or_else(|| id.clone());
            (id.clone(), name)
        }
        AgentChoice::Command(cmd) => {
            let name = cmd.first().cloned().unwrap_or_else(|| "Custom".to_string());
            ("command".to_string(), name)
        }
        AgentChoice::Auto => {
            if let Some(last) = settings.last_agent.as_deref() {
                let name = agents::KNOWN
                    .iter()
                    .find(|a| a.id == last)
                    .map(|a| a.name.to_string())
                    .unwrap_or_else(|| last.to_string());
                (last.to_string(), name)
            } else if let Some(first) = agents::KNOWN.first() {
                (first.id.to_string(), first.name.to_string())
            } else {
                ("auto".to_string(), "Auto".to_string())
            }
        }
    };

    let name = project_name
        .map(str::to_string)
        .or_else(|| {
            root.and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();

    let folder_subtitle = root
        .and_then(|p| {
            let s = p.display().to_string();
            s.rsplit('/').next().map(str::to_string)
        })
        .filter(|s| !s.is_empty() && s != &name);

    let trail_active = root
        .and_then(|r| und_core::trail::Trail::of_project(r).ok().flatten())
        .and_then(|t| t.sessions().ok())
        .map(|s| !s.is_empty())
        .unwrap_or(false);

    json!({
        "project_name": name,
        "folder_subtitle": folder_subtitle,
        "less_motion": settings.less_motion,
        "explained": explained.is_some(),
        "agent_snapshot": {
            "id": agent_id,
            "name": agent_name,
            "active": trail_active,
        },
    })
}

fn spawn_editor(bin: &str, args: &[&str]) -> Result<()> {
    Command::new(bin).args(args).spawn()?;
    Ok(())
}

fn open_system_default(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(path).spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn()?;
    }
    Ok(())
}
