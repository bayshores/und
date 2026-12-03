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

/// Folder -> the first paragraph of its README, as plain text.
pub fn read_readmes(root: &Path, files: &[&str]) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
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
    found
}

/// The README's first paragraph of plain prose: not a title, a badge, a
/// picture, a list, a table or code. Links keep their words.
pub fn first_paragraph(text: &str) -> Option<String> {
    let mut paragraph: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_front_matter = false;
    let mut in_other_section = false;
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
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
        if !in_code && line.starts_with("##") {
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
        let is_list_or_table =
            line.starts_with("- ") || line.starts_with("* ") || line.starts_with('|');
        let skip = in_code
            || line.starts_with('#')
            || line.starts_with('<')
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
            if !in_code && in_other_section && is_list_or_table {
                break;
            }
            continue;
        }
        paragraph.push(line.to_string());
    }
    if !is_prose(&paragraph) {
        return None;
    }
    let text = plain(&paragraph.join(" "));
    Some(shorten(&text, 600))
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

/// Markdown marks taken out: `[words](link)` -> `words`, `**bold**` ->
/// `bold`, `![picture](link)` -> nothing. Code in backticks stays.
fn plain(text: &str) -> String {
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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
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
}
