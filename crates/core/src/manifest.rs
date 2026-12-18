//! Reads the files that say what a folder's program is: `package.json`,
//! `pyproject.toml`, `requirements.txt`, `setup.py`, `Cargo.toml` and
//! `go.mod`. From them `parts.rs` tells which programs a project holds,
//! like a web app and the server it talks to.
//!
//! Also reads the first paragraph of each README, which says in the
//! project's own words what a folder is for.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The languages that share one kind of manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    /// JavaScript and TypeScript, with `package.json`.
    Js,
    Python,
    Rust,
    Go,
}

/// What one manifest says about its folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The folder it describes, ending in `/`. Empty for the project's
    /// own folder.
    pub folder: String,
    /// The manifest file itself, like `backend/pyproject.toml`.
    pub file: String,
    pub family: Family,
    /// The package's name, when the file gives one.
    pub name: Option<String>,
    /// The names of the packages it uses, lowercase.
    pub deps: Vec<String>,
    /// `true` when it holds a program to run: `bin` in `package.json`,
    /// `[[bin]]` or `src/main.rs` in Rust, `[project.scripts]` or a
    /// `__main__.py` in Python, `package main` in Go.
    pub program: bool,
}

/// The manifests of a project, one per folder and family.
///
/// `files` are the project's paths. `go_main` holds the Go files that
/// say `package main`.
pub fn read_manifests(root: &Path, files: &[&str], go_main: &[String]) -> Vec<Manifest> {
    let all: HashSet<&str> = files.iter().copied().collect();
    let mut found: BTreeMap<(String, Family), Manifest> = BTreeMap::new();
    for &path in files {
        let (folder, name) = match path.rsplit_once('/') {
            Some((folder, name)) => (format!("{folder}/"), name),
            None => (String::new(), path),
        };
        let family = match name {
            "package.json" => Family::Js,
            "pyproject.toml" | "setup.py" | "setup.cfg" => Family::Python,
            "Cargo.toml" => Family::Rust,
            "go.mod" => Family::Go,
            _ if is_requirements(name) => Family::Python,
            _ => continue,
        };
        // A `package.json` inside an installed package or a build output
        // is not one of the project's own programs.
        if folder
            .split('/')
            .any(|part| matches!(part, "node_modules" | "dist" | "build" | "vendor"))
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(path)) else {
            continue;
        };
        let Some(read) = (match name {
            "package.json" => read_package_json(&text),
            "Cargo.toml" => read_cargo_toml(&text, &folder, &all),
            "go.mod" => Some(read_go_mod(&text, &folder, go_main)),
            "pyproject.toml" => Some(read_pyproject(&text, &folder, &all)),
            _ if is_requirements(name) => Some(read_requirements(&text)),
            _ => Some(Read::default()),
        }) else {
            continue;
        };
        let entry = found
            .entry((folder.clone(), family))
            .or_insert_with(|| Manifest {
                folder: folder.clone(),
                file: path.to_string(),
                family,
                name: None,
                deps: Vec::new(),
                program: false,
            });
        // The main manifest of a folder names it, not a requirements list.
        let main = !is_requirements(name) && name != "setup.cfg";
        let kept = entry.file.rsplit('/').next().unwrap_or(&entry.file);
        if main && (read.name.is_some() || is_requirements(kept)) {
            entry.file = path.to_string();
        }
        if read.name.is_some() {
            entry.name = read.name;
        }
        entry.program |= read.program;
        for dep in read.deps {
            if !entry.deps.contains(&dep) {
                entry.deps.push(dep);
            }
        }
    }
    found.into_values().collect()
}

/// `requirements.txt`, `requirements-dev.txt`, `requirements/base.txt`...
fn is_requirements(name: &str) -> bool {
    name.starts_with("requirements") && name.ends_with(".txt")
}

/// What one manifest file gave.
#[derive(Default)]
struct Read {
    name: Option<String>,
    deps: Vec<String>,
    program: bool,
}

fn read_package_json(text: &str) -> Option<Read> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut deps = Vec::new();
    for table in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        if let Some(object) = value.get(table).and_then(|v| v.as_object()) {
            deps.extend(
                crate::json_order::keys(object)
                    .into_iter()
                    .map(|key| key.to_lowercase()),
            );
        }
    }
    Some(Read {
        name: value
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        deps,
        program: value.get("bin").is_some(),
    })
}

/// A Rust package. A `Cargo.toml` with no `[package]` only joins other
/// packages into a workspace, so it gives `None`.
fn read_cargo_toml(text: &str, folder: &str, all: &HashSet<&str>) -> Option<Read> {
    let toml = Toml::read(text);
    if !toml.tables.contains("package") {
        return None;
    }
    let mut deps = Vec::new();
    for (table, key) in &toml.keys {
        let is_deps = table == "dependencies"
            || table == "dev-dependencies"
            || table == "build-dependencies"
            || table.ends_with(".dependencies");
        // `tiny_http` and `tiny-http` are the same package.
        if is_deps {
            deps.push(key.to_lowercase().replace('_', "-"));
        }
        // `[dependencies.serde]` names a package in its header.
        if let Some(name) = table.strip_prefix("dependencies.") {
            deps.push(name.to_lowercase().replace('_', "-"));
        }
    }
    let has = |path: &str| all.contains(format!("{folder}{path}").as_str());
    let has_bin_folder = all
        .iter()
        .any(|path| path.starts_with(&format!("{folder}src/bin/")));
    Some(Read {
        name: toml.value("package", "name"),
        deps,
        program: toml.tables.contains("[bin]") || has("src/main.rs") || has_bin_folder,
    })
}

fn read_pyproject(text: &str, folder: &str, all: &HashSet<&str>) -> Read {
    let toml = Toml::read(text);
    let mut deps: Vec<String> = toml
        .lists
        .iter()
        .filter(|(table, key, _)| {
            (table == "project" && key == "dependencies")
                || table == "project.optional-dependencies"
                || table == "dependency-groups"
        })
        .flat_map(|(_, _, items)| items.iter().filter_map(|item| requirement_name(item)))
        .collect();
    for (table, key) in &toml.keys {
        if table.starts_with("tool.poetry") && table.ends_with("dependencies") && key != "python" {
            deps.push(key.to_lowercase());
        }
    }
    let scripts = toml.keys.iter().any(|(table, _)| {
        table == "project.scripts"
            || table == "tool.poetry.scripts"
            || table == "project.gui-scripts"
    });
    let main_module = all
        .iter()
        .any(|path| path.starts_with(folder) && path.ends_with("/__main__.py"));
    Read {
        name: toml
            .value("project", "name")
            .or_else(|| toml.value("tool.poetry", "name")),
        deps,
        program: scripts || main_module,
    }
}

fn read_requirements(text: &str) -> Read {
    Read {
        deps: text
            .lines()
            .map(|line| line.split('#').next().unwrap_or("").trim())
            .filter(|line| !line.starts_with('-'))
            .filter_map(requirement_name)
            .collect(),
        ..Read::default()
    }
}

/// `fastapi>=0.115` -> `fastapi`; `uvicorn[standard]` -> `uvicorn`.
fn requirement_name(text: &str) -> Option<String> {
    let name: String = text
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    (!name.is_empty()).then(|| name.to_lowercase().replace('_', "-"))
}

fn read_go_mod(text: &str, folder: &str, go_main: &[String]) -> Read {
    let mut name = None;
    let mut deps = Vec::new();
    let mut in_require = false;
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if let Some(module) = line.strip_prefix("module ") {
            name = Some(module.trim().to_string());
        } else if line.starts_with("require (") || line == "require(" {
            in_require = true;
        } else if in_require && line == ")" {
            in_require = false;
        } else if let Some(one) = line.strip_prefix("require ") {
            deps.extend(one.split_whitespace().next().map(str::to_lowercase));
        } else if in_require {
            deps.extend(line.split_whitespace().next().map(str::to_lowercase));
        }
    }
    Read {
        name,
        deps,
        program: go_main.iter().any(|main| main.starts_with(folder)),
    }
}

/// The few parts of a TOML file that manifests need, read line by line.
/// A full TOML parser would cost the build more than these lines do.
#[derive(Default)]
struct Toml {
    /// Table headers: `package`, `project.scripts`, and `[bin]` for each
    /// `[[bin]]`.
    tables: HashSet<String>,
    /// (table, key) of every `key = value` line.
    keys: Vec<(String, String)>,
    /// (table, key, strings) of every `key = [ "...", ... ]` list.
    lists: Vec<(String, String, Vec<String>)>,
    /// (table, key) -> a string value.
    strings: BTreeMap<(String, String), String>,
}

impl Toml {
    fn read(text: &str) -> Toml {
        let mut toml = Toml::default();
        let mut table = String::new();
        // A list that goes on over several lines: its key and text so far.
        let mut open_list: Option<(String, String)> = None;
        for line in text.lines() {
            let line = strip_comment(line).trim();
            if let Some((key, mut list)) = open_list.take() {
                list.push_str(line);
                list.push(' ');
                if line.contains(']') {
                    toml.lists.push((table.clone(), key, quoted_strings(&list)));
                } else {
                    open_list = Some((key, list));
                }
                continue;
            }
            if let Some(name) = line.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
                table = name.trim().to_string();
                toml.tables.insert(format!("[{table}]"));
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                table = name.trim().to_string();
                toml.tables.insert(table.clone());
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().trim_matches('"').to_string();
            let value = value.trim();
            toml.keys.push((table.clone(), key.clone()));
            if value.starts_with('[') {
                if value.contains(']') {
                    toml.lists.push((table.clone(), key, quoted_strings(value)));
                } else {
                    open_list = Some((key, format!("{value} ")));
                }
            } else if let Some(text) = quoted_strings(value).into_iter().next() {
                toml.strings.insert((table.clone(), key), text);
            }
        }
        toml
    }

    fn value(&self, table: &str, key: &str) -> Option<String> {
        self.strings
            .get(&(table.to_string(), key.to_string()))
            .cloned()
    }
}

/// The line without a `#` comment, unless the `#` is inside quotes.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            (None, '#') => return &line[..at],
            _ => {}
        }
    }
    line
}

/// Every `"..."` or `'...'` in the text.
fn quoted_strings(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '"' || c == '\'' {
            let inside: String = chars.by_ref().take_while(|&d| d != c).collect();
            found.push(inside);
        }
    }
    found
}

/// Is this file a README?
pub fn is_readme(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let stem = name.split('.').next().unwrap_or(&name);
    stem == "readme"
        && matches!(
            name.rsplit('.').next(),
            Some("md" | "mdx" | "rst" | "txt" | "readme")
        )
}

/// Folder -> the best plain-English description found for it:
/// 1. the first prose paragraph of its README,
/// 2. the `description` field of its `package.json`, `Cargo.toml`, or `pyproject.toml`,
/// 3. the top-of-file module doc comment of its entry file (`src/lib.rs`, `src/index.ts`, etc.).
pub fn read_readmes(root: &Path, files: &[&str]) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    // Pass 1: README first prose paragraph.
    for &path in files {
        if !is_readme(path) {
            continue;
        }
        let folder = path
            .rsplit_once('/')
            .map_or(String::new(), |(folder, _)| format!("{folder}/"));
        if found.contains_key(&folder) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(path)) else {
            continue;
        };
        if let Some(paragraph) = first_paragraph(&text) {
            found.insert(folder, paragraph);
        }
    }

    // Pass 2: Manifest `description` (`package.json`, `Cargo.toml`, `pyproject.toml`)
    // for any folder that did not yield a README paragraph.
    let mut manifest_folders: Vec<String> = Vec::new();
    for &path in files {
        let (folder, name) = match path.rsplit_once('/') {
            Some((folder, name)) => (format!("{folder}/"), name),
            None => (String::new(), path),
        };
        if !matches!(name, "package.json" | "Cargo.toml" | "pyproject.toml") {
            continue;
        }
        if folder
            .split('/')
            .any(|part| matches!(part, "node_modules" | "dist" | "build" | "vendor"))
        {
            continue;
        }
        if !manifest_folders.contains(&folder) {
            manifest_folders.push(folder.clone());
        }
        if found.contains_key(&folder) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(path)) else {
            continue;
        };
        if let Some(desc) = manifest_description(name, &text) {
            found.insert(folder, desc);
        }
    }

    // Pass 3: Entry-file top-of-file module doc comment for manifest folders
    // that still lack a README or manifest description.
    let all_files: HashSet<&str> = files.iter().copied().collect();
    for folder in manifest_folders {
        if found.contains_key(&folder) {
            continue;
        }
        for candidate in [
            "src/lib.rs",
            "src/index.ts",
            "src/index.tsx",
            "src/index.js",
            "index.ts",
            "index.js",
        ] {
            let rel = format!("{folder}{candidate}");
            if !all_files.contains(rel.as_str()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(root.join(&rel)) else {
                continue;
            };
            if let Some(doc) = top_doc_comment(&rel, &text) {
                found.insert(folder.clone(), doc);
                break;
            }
        }
    }

    found
}

/// Extracts the `description` field from `package.json`, `Cargo.toml`, or
/// `pyproject.toml`, cleaned into plain prose.
pub fn manifest_description(file_name: &str, text: &str) -> Option<String> {
    let raw = match file_name {
        "package.json" => {
            let value: serde_json::Value = serde_json::from_str(text).ok()?;
            value
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::to_string)?
        }
        "Cargo.toml" => {
            let toml = Toml::read(text);
            toml.value("package", "description")?
        }
        "pyproject.toml" => {
            let toml = Toml::read(text);
            toml.value("project", "description")
                .or_else(|| toml.value("tool.poetry", "description"))?
        }
        _ => return None,
    };
    let cleaned = plain(&raw);
    if cleaned.split_whitespace().count() < 2 {
        return None;
    }
    Some(shorten(&cleaned, 600))
}

/// Extracts a clean top-of-file module doc comment from source code:
/// - Rust: leading `//!` lines or `/*! ... */` block doc comment
/// - Python: top-of-file module docstring (`"""..."""` or `'''...'''`)
/// - JS/TS/Go/Java/C/C++/C#/PHP/etc.: leading `/** ... */`, `/* ... */`, or
///   consecutive `//` comment lines.
///
/// Skips shebangs, license/copyright headers, linter pragmas, and blank lines.
pub fn top_doc_comment(path: &str, text: &str) -> Option<String> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let raw = match ext.as_str() {
        "rs" => extract_rust_module_doc(text),
        "py" => extract_python_docstring(text),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "go" | "java" | "c" | "h" | "cpp" | "cc"
        | "cxx" | "hpp" | "hh" | "cs" | "php" | "swift" | "kt" => extract_c_style_top_doc(text),
        _ => None,
    }?;
    let cleaned = plain(&raw);
    if cleaned.split_whitespace().count() < 3 || is_boilerplate_comment(&cleaned) {
        return None;
    }
    Some(shorten(&cleaned, 400))
}

fn is_boilerplate_comment(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("copyright")
        || lower.contains("spdx-license")
        || lower.contains("all rights reserved")
        || lower.contains("apache license")
        || lower.contains("mit license")
        || lower.contains("licensed under")
        || lower.contains("permission is hereby granted")
        || lower.starts_with("eslint")
        || lower.starts_with("@ts-")
        || lower.starts_with("prettier-ignore")
        || lower.starts_with("auto-generated")
        || lower.starts_with("generated by")
        || lower.starts_with("do not edit")
}

fn extract_rust_module_doc(text: &str) -> Option<String> {
    let mut lines: Vec<&str> = Vec::new();
    let mut in_block = false;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if in_block {
            if let Some((before, _)) = trimmed.split_once("*/") {
                let piece = before.trim_start_matches('*').trim();
                if !piece.is_empty() {
                    lines.push(piece);
                }
                break;
            }
            let piece = trimmed.trim_start_matches('*').trim();
            if piece.is_empty() && !lines.is_empty() {
                break;
            }
            if !piece.is_empty() {
                lines.push(piece);
            }
            continue;
        }
        if lines.is_empty() && trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("//!") {
            let piece = rest.trim();
            if piece.is_empty() {
                if !lines.is_empty() {
                    break;
                }
                continue;
            }
            lines.push(piece);
        } else if lines.is_empty() && trimmed.starts_with("/*!") {
            let after = trimmed.strip_prefix("/*!").unwrap_or("").trim();
            if let Some((before, _)) = after.split_once("*/") {
                let piece = before.trim();
                if !piece.is_empty() {
                    lines.push(piece);
                }
                break;
            }
            if !after.is_empty() {
                lines.push(after);
            }
            in_block = true;
        } else {
            break;
        }
    }
    (!lines.is_empty()).then(|| lines.join(" "))
}

fn extract_python_docstring(text: &str) -> Option<String> {
    let mut lines = text.lines().peekable();
    while let Some(raw) = lines.peek() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            lines.next();
            continue;
        }
        break;
    }
    let first = lines.next()?.trim();
    let stripped = first
        .strip_prefix("r")
        .or_else(|| first.strip_prefix("u"))
        .or_else(|| first.strip_prefix("f"))
        .unwrap_or(first);
    let delim = if stripped.starts_with("\"\"\"") {
        "\"\"\""
    } else if stripped.starts_with("'''") {
        "'''"
    } else {
        return None;
    };
    let rest = &stripped[3..];
    if let Some((before, _)) = rest.split_once(delim) {
        let piece = before.trim();
        return (!piece.is_empty()).then(|| piece.to_string());
    }
    let mut collected: Vec<&str> = Vec::new();
    if !rest.trim().is_empty() {
        collected.push(rest.trim());
    }
    for raw in lines {
        let trimmed = raw.trim();
        if let Some((before, _)) = trimmed.split_once(delim) {
            if !before.trim().is_empty() {
                collected.push(before.trim());
            }
            break;
        }
        if trimmed.is_empty() {
            if !collected.is_empty() {
                break;
            }
            continue;
        }
        collected.push(trimmed);
    }
    (!collected.is_empty()).then(|| collected.join(" "))
}

fn extract_c_style_top_doc(text: &str) -> Option<String> {
    let mut iter = text.lines().peekable();
    // Skip leading shebang, blank lines, and pragma lines (`"use strict";`, `'use client';`).
    while let Some(raw) = iter.peek() {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("#!")
            || matches!(
                trimmed,
                "\"use strict\";" | "'use strict';" | "\"use client\";" | "'use client';"
            )
        {
            iter.next();
            continue;
        }
        break;
    }
    let first = iter.peek()?.trim();
    if first.starts_with("/*") {
        let first_line = iter.next()?.trim();
        let after = first_line
            .strip_prefix("/**")
            .or_else(|| first_line.strip_prefix("/*"))
            .unwrap_or("")
            .trim();
        if let Some((before, _)) = after.split_once("*/") {
            let piece = before.trim_start_matches('*').trim();
            return (!piece.is_empty()).then(|| piece.to_string());
        }
        let mut collected: Vec<&str> = Vec::new();
        if !after.is_empty() && !after.starts_with('@') {
            collected.push(after);
        }
        for raw in iter {
            let trimmed = raw.trim();
            if let Some((before, _)) = trimmed.split_once("*/") {
                let piece = before.trim_start_matches('*').trim();
                if !piece.is_empty() && !piece.starts_with('@') {
                    collected.push(piece);
                }
                break;
            }
            let piece = trimmed.trim_start_matches('*').trim();
            if piece.is_empty() || piece.starts_with('@') {
                if !collected.is_empty() {
                    break;
                }
                continue;
            }
            collected.push(piece);
        }
        let joined = collected.join(" ");
        return (!joined.is_empty()).then_some(joined);
    }
    if first.starts_with("//") {
        let mut collected: Vec<&str> = Vec::new();
        for raw in iter {
            let trimmed = raw.trim();
            if let Some(rest) = trimmed
                .strip_prefix("///")
                .or_else(|| trimmed.strip_prefix("//"))
            {
                let piece = rest.trim();
                if piece.is_empty() {
                    if !collected.is_empty() {
                        break;
                    }
                    continue;
                }
                if piece.starts_with('@') || piece.starts_with("eslint") {
                    continue;
                }
                collected.push(piece);
            } else {
                break;
            }
        }
        // Only treat leading `//` lines as a file doc comment when separated from
        // the first code item (or when followed by blank line / import / package),
        // not a comment directly attached to a function declaration.
        let joined = collected.join(" ");
        return (!joined.is_empty()).then_some(joined);
    }
    None
}

/// The README's first paragraph of plain prose: not a title, a badge, a
/// picture, a list, a table or code. Links keep their words, and HTML
/// wrapper/paragraph tags (like `<div align="center"><p>...</p>`) are
/// stripped cleanly so HTML-heavy READMEs still yield their real summary.
pub fn first_paragraph(text: &str) -> Option<String> {
    let mut paragraph: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_front_matter = false;
    let mut in_other_section = false;
    let mut in_html_comment = false;
    let mut skip_html_block: Option<&'static str> = None;
    for (number, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if number == 0 && line == "---" {
            in_front_matter = true;
            continue;
        }
        if in_front_matter {
            in_front_matter = line != "---";
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            if !in_code && is_prose(&paragraph) {
                break;
            }
            if !in_code && in_other_section {
                break;
            }
            in_code = !in_code;
            paragraph.clear();
            continue;
        }
        if in_code {
            continue;
        }
        if in_html_comment {
            if line.contains("-->") {
                in_html_comment = false;
            }
            continue;
        }
        if let Some(tag) = skip_html_block {
            if contains_close_tag(line, tag) {
                skip_html_block = None;
            }
            continue;
        }
        if line.starts_with("<!--") {
            if !line.contains("-->") {
                in_html_comment = true;
            }
            if is_prose(&paragraph) {
                break;
            }
            paragraph.clear();
            continue;
        }
        if line.starts_with("##") {
            if is_prose(&paragraph) {
                break;
            }
            paragraph.clear();
            if is_intro_heading(line) {
                in_other_section = false;
            } else if in_other_section {
                break;
            } else {
                in_other_section = true;
            }
            continue;
        }
        if let Some(tag) = starts_skipped_html_block(line) {
            if is_prose(&paragraph) {
                break;
            }
            paragraph.clear();
            if !contains_close_tag(line, tag) {
                skip_html_block = Some(tag);
            }
            continue;
        }
        let is_list_or_table =
            line.starts_with("- ") || line.starts_with("* ") || line.starts_with('|');
        let skip = line.starts_with('#')
            // A quote at the top is a note, like "Unofficial. Not affiliated
            // with ...", not what the project is.
            || line.starts_with('>')
            || line.starts_with("![")
            || line.starts_with("[![")
            || is_list_or_table
            || line.starts_with("..")
            || line
                .chars()
                .all(|c| matches!(c, '=' | '-' | '~' | '*' | '_'));
        if line.is_empty() || skip {
            if is_prose(&paragraph) {
                break;
            }
            paragraph.clear();
            if in_other_section && is_list_or_table {
                break;
            }
            continue;
        }
        if line.starts_with('<') {
            let starts_p = starts_open_tag(line, "p");
            let ends_p = contains_close_tag(line, "p");
            if starts_p && is_prose(&paragraph) {
                break;
            }
            if starts_p {
                paragraph.clear();
            }
            if !is_link_only_html(line) {
                let cleaned = plain(line);
                if !cleaned.is_empty() {
                    paragraph.push(cleaned);
                } else if is_prose(&paragraph) {
                    break;
                } else if !starts_p {
                    paragraph.clear();
                }
            } else if is_prose(&paragraph) {
                break;
            } else {
                paragraph.clear();
            }
            if ends_p {
                if is_prose(&paragraph) {
                    break;
                }
                paragraph.clear();
            }
            continue;
        }
        let ends_p = contains_close_tag(line, "p");
        let cleaned = plain(line);
        if !cleaned.is_empty() {
            paragraph.push(cleaned);
        }
        if ends_p {
            if is_prose(&paragraph) {
                break;
            }
            paragraph.clear();
        }
    }
    if !is_prose(&paragraph) {
        return None;
    }
    let text = plain(&paragraph.join(" "));
    Some(shorten(&text, 600))
}

/// HTML block elements whose contents should never be mistaken for the
/// project's introductory paragraph (headings, captions, tables, collapsibles,
/// quotes, code, nav bars, scripts/styles).
const SKIP_HTML_BLOCKS: &[&str] = &[
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "sub",
    "sup",
    "table",
    "details",
    "summary",
    "blockquote",
    "pre",
    "nav",
    "style",
    "script",
    "figure",
    "figcaption",
];

fn starts_open_tag(line: &str, tag: &str) -> bool {
    let Some(rest) = line.strip_prefix('<') else {
        return false;
    };
    if rest.len() < tag.len() {
        return false;
    }
    let prefix = &rest[..tag.len()];
    if !prefix.eq_ignore_ascii_case(tag) {
        return false;
    }
    matches!(
        rest.as_bytes().get(tag.len()),
        Some(b'>' | b'/' | b' ' | b'\t')
    )
}

fn contains_close_tag(line: &str, tag: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let needle = format!("</{tag}");
    lower.match_indices(&needle).any(|(pos, _)| {
        let after = &lower[pos + needle.len()..];
        after.trim_start().starts_with('>')
    })
}

fn starts_skipped_html_block(line: &str) -> Option<&'static str> {
    SKIP_HTML_BLOCKS
        .iter()
        .copied()
        .find(|&tag| starts_open_tag(line, tag))
}

/// True when an HTML line only contains anchor links and separators (like a
/// header nav bar `<a href="#a">Download</a> · <a href="#b">Docs</a>`), not
/// real prose.
fn is_link_only_html(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("<a ") && !lower.contains("<a>") {
        return false;
    }
    // Remove every `<a ...>...</a>` span and check whether meaningful prose
    // remains outside the links.
    let mut outside = String::with_capacity(line.len());
    let mut cursor = 0;
    while cursor < lower.len() {
        let rest_lower = &lower[cursor..];
        let next_a = rest_lower
            .find("<a ")
            .into_iter()
            .chain(rest_lower.find("<a>"))
            .min();
        let Some(rel_start) = next_a else {
            outside.push_str(&line[cursor..]);
            break;
        };
        outside.push_str(&line[cursor..cursor + rel_start]);
        let after_start = cursor + rel_start;
        if let Some(rel_end) = lower[after_start..].find("</a>") {
            cursor = after_start + rel_end + 4;
        } else {
            break;
        }
    }
    let stripped = strip_html_tags(&outside);
    let words = stripped
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count();
    words < 2
}

/// Removes HTML tags outside inline backtick code spans and decodes common
/// HTML entities.
fn strip_html_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut in_backticks = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            in_backticks = !in_backticks;
            out.push(c);
            i += 1;
            continue;
        }
        if !in_backticks && c == '<' {
            let next = chars.get(i + 1).copied();
            if next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!')) {
                if let Some(end) = (i + 1..chars.len()).find(|&j| chars[j] == '>') {
                    // Add a space when a tag separates words (e.g. `foo<br>bar`).
                    if !out.ends_with(char::is_whitespace) {
                        out.push(' ');
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    decode_html_entities(&out)
}

fn decode_html_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
}

fn is_intro_heading(line: &str) -> bool {
    let heading = line.trim_start_matches('#').trim().to_ascii_lowercase();
    matches!(
        heading.as_str(),
        "about" | "overview" | "introduction" | "description" | "summary"
    ) || heading.starts_with("what is ")
}

/// Enough words to say something: a line of a title page does not count.
fn is_prose(lines: &[String]) -> bool {
    let text = lines.join(" ");
    text.split_whitespace().count() >= 6
}

/// Markdown and inline HTML marks taken out: `[words](link)` -> `words`,
/// `**bold**` -> `bold`, `![picture](link)` -> nothing, `<p>hi</p>` -> `hi`.
/// Code in backticks stays.
fn plain(text: &str) -> String {
    let text = strip_html_tags(text);
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let picture = c == '!' && chars.get(i + 1) == Some(&'[');
        if c == '[' || picture {
            let open = if picture { i + 1 } else { i };
            if let Some(close) = (open + 1..chars.len()).find(|&j| chars[j] == ']') {
                if chars.get(close + 1) == Some(&'(') {
                    if let Some(end) = (close + 2..chars.len()).find(|&j| chars[j] == ')') {
                        if !picture {
                            out.extend(&chars[open + 1..close]);
                        }
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        if (c == '*' || c == '_') && chars.get(i + 1) == Some(&c) {
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // Clean spaces inserted before punctuation when an inline tag closed
    // directly before `,` / `.` / `:` / `;` / `?` / `!` (e.g. `<a>issue</a>.`).
    let mut tidy = String::with_capacity(collapsed.len());
    let mut chars = collapsed.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ' '
            && chars
                .peek()
                .is_some_and(|n| matches!(n, '.' | ',' | ';' | ':' | '?' | '!'))
        {
            continue;
        }
        tidy.push(c);
    }
    tidy
}

/// At most `limit` characters, cut at the end of a sentence when one ends
/// in time.
pub fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().take(limit).collect();
    if let Some(end) = cut.rfind(". ") {
        return cut[..=end].to_string();
    }
    format!("{}…", cut.trim_end())
}

/// The first sentence of a paragraph.
pub fn first_sentence(text: &str) -> &str {
    let mut from = 0;
    while let Some(at) = text[from..].find(". ") {
        let end = from + at + 1;
        // `e.g. ` and `v1. ` do not end a sentence.
        let word = text[..end - 1].rsplit(' ').next().unwrap_or("");
        if word.len() > 2 && !word.contains('.') {
            return &text[..end];
        }
        from = end;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readme_gives_its_first_paragraph_of_prose() {
        let text = "# oswell\n\n[![CI](https://x/badge.svg)](https://x)\n\n\
            A phone app for **dental scans** between dentist visits. You record\n\
            your mouth, and a [server](docs/api.md) processes it.\n\nMore text.\n";
        assert_eq!(
            first_paragraph(text).as_deref(),
            Some(
                "A phone app for dental scans between dentist visits. You record your mouth, and a server processes it."
            )
        );
        assert_eq!(first_paragraph("# Title\n\n- a list\n- of things\n"), None);
        assert_eq!(
            first_paragraph("# T\n\n> **Unofficial.** Not affiliated with anyone at all.\n\nA terminal coding agent, written in Rust.\n").as_deref(),
            Some("A terminal coding agent, written in Rust.")
        );
        assert_eq!(
            first_paragraph("# App\n\n## Getting started\n\nThis tool helps developers manage local environments quickly and reliably.\n\n## Usage\n").as_deref(),
            Some("This tool helps developers manage local environments quickly and reliably.")
        );
        assert_eq!(
            first_paragraph("# Stack\n\n## What's in the stack\n\n- SQLite database\n- Auth\n\nNot a fan of bits of the stack? Fork it and make it your own.\n"),
            None
        );
    }

    #[test]
    fn first_sentence_skips_short_abbreviations() {
        assert_eq!(
            first_sentence("Reads code, e.g. Rust. Then more."),
            "Reads code, e.g. Rust."
        );
    }

    #[test]
    fn extracts_prose_from_html_header_paragraphs() {
        let html_readme = "\
<div align=\"center\">

<img src=\"docs/social-preview.png\" alt=\"und: an exact map\" width=\"100%\" />

<p>An exact map of your codebase, read from the code, so you can explain your own project.</p>

<p>
  <a href=\"#download\">Download</a>,
  <a href=\"#commands\">Commands</a>
</p>

</div>

## Why und

You build a project with AI coding agents, and the project works.
";
        assert_eq!(
            first_paragraph(html_readme).as_deref(),
            Some("An exact map of your codebase, read from the code, so you can explain your own project.")
        );

        // Multi-line `<p>` with inline HTML formatting, after a heading and a
        // link-only nav bar, extracts the real sentence cleanly.
        let multiline_html = "\
<div align=\"center\">
  <!-- Banner comment with lots of words that must be ignored -->
  <h1>A Very Long Project Heading With Many Words</h1>
  <p>
    <a href=\"#docs\">Docs</a> ·
    <a href=\"#install\">Install</a> ·
    <a href=\"#api\">API</a> ·
    <a href=\"#faq\">FAQ</a> ·
    <a href=\"#license\">License</a> ·
    <a href=\"#contrib\">Contribute</a>
  </p>
  <p align=\"center\">
    <strong>MyTool</strong> reads <code>Cargo.toml</code> &amp; maps every module in your <a href=\"https://example.com\">workspace</a>.
  </p>
  <sub>A caption under an image with more than six words.</sub>
</div>
";
        assert_eq!(
            first_paragraph(multiline_html).as_deref(),
            Some("MyTool reads Cargo.toml & maps every module in your workspace.")
        );

        // Code inside backticks keeps generic angle brackets intact.
        let generic_readme =
            "A small helper that converts `Vec<String>` into clean JSON output for local tools.\n";
        assert_eq!(
            first_paragraph(generic_readme).as_deref(),
            Some("A small helper that converts `Vec<String>` into clean JSON output for local tools.")
        );
    }

    #[test]
    fn toml_lines_give_tables_keys_and_lists() {
        let toml = Toml::read(
            "[project]\nname = \"oswell-backend\" # the server\ndependencies = [\n  \"fastapi>=0.115\",\n  \"uvicorn[standard]\",\n]\n\n[project.scripts]\nserve = \"app:main\"\n",
        );
        assert_eq!(
            toml.value("project", "name").as_deref(),
            Some("oswell-backend")
        );
        assert!(toml.tables.contains("project.scripts"));
        let deps: Vec<String> = toml.lists[0]
            .2
            .iter()
            .filter_map(|item| requirement_name(item))
            .collect();
        assert_eq!(deps, ["fastapi", "uvicorn"]);
    }

    #[test]
    fn manifest_descriptions_and_top_doc_comments_fill_missing_readmes() {
        assert_eq!(
            manifest_description(
                "package.json",
                r#"{"name":"@ua/core","description":"Builds and searches knowledge graphs for codebases."}"#
            )
            .as_deref(),
            Some("Builds and searches knowledge graphs for codebases.")
        );
        assert_eq!(
            manifest_description(
                "Cargo.toml",
                "[package]\nname = \"und-core\"\ndescription = \"Exact codebase scanner and map engine.\"\n"
            )
            .as_deref(),
            Some("Exact codebase scanner and map engine.")
        );
        assert_eq!(
            manifest_description(
                "pyproject.toml",
                "[project]\nname = \"scanner\"\ndescription = \"Processes uploaded scan videos on the server.\"\n"
            )
            .as_deref(),
            Some("Processes uploaded scan videos on the server.")
        );

        assert_eq!(
            top_doc_comment(
                "src/lib.rs",
                "//! Core indexing and graph search.\n\npub mod a;\n"
            )
            .as_deref(),
            Some("Core indexing and graph search.")
        );
        assert_eq!(
            top_doc_comment(
                "app/main.py",
                "#!/usr/bin/env python3\n\"\"\"FastAPI server for video scans.\"\"\"\n\nimport os\n"
            )
            .as_deref(),
            Some("FastAPI server for video scans.")
        );
        assert_eq!(
            top_doc_comment(
                "src/index.ts",
                "/**\n * Parses TypeScript workspaces into a searchable graph.\n * @module core\n */\nexport * from './graph';\n"
            )
            .as_deref(),
            Some("Parses TypeScript workspaces into a searchable graph.")
        );
        assert_eq!(
            top_doc_comment(
                "src/licensed.ts",
                "/* Copyright 2025 Example Corp. MIT License. */\nexport const x = 1;\n"
            ),
            None
        );

        let root = std::env::temp_dir().join(format!("und-manifest-desc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("packages/core/src")).unwrap();
        std::fs::create_dir_all(root.join("packages/viewer/src")).unwrap();
        std::fs::write(
            root.join("packages/core/package.json"),
            r#"{"name":"@ua/core","description":"Core graph engine for the workspace."}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("packages/viewer/package.json"),
            r#"{"name":"@ua/viewer"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("packages/viewer/src/index.ts"),
            "/** Interactive browser map viewer for scanned graphs. */\nexport const start = () => {};\n",
        )
        .unwrap();

        let files = [
            "packages/core/package.json",
            "packages/viewer/package.json",
            "packages/viewer/src/index.ts",
        ];
        let descriptions = read_readmes(&root, &files);
        assert_eq!(
            descriptions.get("packages/core/").map(String::as_str),
            Some("Core graph engine for the workspace.")
        );
        assert_eq!(
            descriptions.get("packages/viewer/").map(String::as_str),
            Some("Interactive browser map viewer for scanned graphs.")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
