//! Turns the text of a TypeScript / JavaScript import (`./utils`, `@/lib/db`,
//! `@scope/pkg`) into the project file it points to.
//!
//! The rules for relative imports, extension probing and tsconfig `paths`
//! are ported from Understand-Anything's `extract-import-map.mjs` (MIT).
//! The workspace-package rule (importing a sibling package by its
//! `package.json` name) is new.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde_json::Value;

/// Where an import leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportTarget {
    /// A file inside the project (path relative to the project root).
    File(String),
    /// A folder inside the project. A Go package is a folder of files.
    Folder(String),
    /// The import points inside the project, but no file matched.
    Missing,
    /// A library from outside the project, such as `react`.
    External,
}

/// Extensions tried when an import has none: `./foo` -> `./foo.ts`, ...
const EXTENSION_PROBES: &[&str] = &[
    ".ts",
    ".tsx",
    ".d.ts",
    ".mts",
    ".cts",
    ".js",
    ".jsx",
    ".mjs",
    ".cjs",
    ".vue",
    ".svelte",
    ".astro",
    "/index.ts",
    "/index.tsx",
    "/index.js",
    "/index.jsx",
    "/index.mjs",
];

/// Modern TypeScript projects write `import "./config.js"` even though the
/// file on disk is `config.ts`. For each written extension, these are the
/// real extensions to try, in order.
const COMPILED_TO_SOURCE: &[(&str, &[&str])] = &[
    (".js", &[".ts", ".tsx", ".js", ".jsx"]),
    (".jsx", &[".tsx", ".jsx"]),
    (".mjs", &[".mts", ".mjs", ".ts"]),
    (".cjs", &[".cts", ".cjs", ".ts"]),
];

/// The parts of one `tsconfig.json` that affect imports.
#[derive(Debug, Default)]
struct TsConfig {
    /// `compilerOptions.baseUrl`, if the file sets one.
    base_url: Option<String>,
    /// `compilerOptions.paths`: alias pattern -> target patterns.
    paths: Vec<(String, Vec<String>)>,
}

/// One `package.json` that has a `name`.
#[derive(Debug)]
struct Package {
    name: String,
    /// Folder of the package, relative to the project root ("" = root).
    dir: String,
    /// Entry files named by the package (`source`, `main`, `module`, `types`).
    entries: Vec<String>,
}

pub struct TsJsResolver {
    file_set: HashSet<String>,
    /// Folder (relative to root, "" = root) -> its tsconfig.
    ts_configs: BTreeMap<String, TsConfig>,
    packages: Vec<Package>,
}

impl TsJsResolver {
    /// `paths` is every file found in the project.
    pub fn load(root: &Path, paths: &[String]) -> TsJsResolver {
        let mut ts_configs = BTreeMap::new();
        let mut packages = Vec::new();

        for path in paths {
            let file_name = path.rsplit('/').next().unwrap_or(path);
            match file_name {
                "tsconfig.json" | "jsconfig.json" => {
                    if let Some(json) = read_json(root, path) {
                        // tsconfig.json wins over jsconfig.json in the same folder.
                        if file_name == "tsconfig.json" || !ts_configs.contains_key(dir_of(path)) {
                            ts_configs.insert(dir_of(path).to_string(), parse_ts_config(&json));
                        }
                    }
                }
                "package.json" => {
                    if let Some(json) = read_json(root, path) {
                        if let Some(name) = json.get("name").and_then(Value::as_str) {
                            let entries = ["source", "main", "module", "types"]
                                .iter()
                                .filter_map(|key| json.get(*key).and_then(Value::as_str))
                                .map(|entry| entry.trim_start_matches("./").to_string())
                                .collect();
                            packages.push(Package {
                                name: name.to_string(),
                                dir: dir_of(path).to_string(),
                                entries,
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        TsJsResolver {
            file_set: paths.iter().cloned().collect(),
            ts_configs,
            packages,
        }
    }

    /// `source` is the text inside the quotes. `importer` is the path of the
    /// file that contains the import.
    pub fn resolve(&self, source: &str, importer: &str) -> ImportTarget {
        let source = source.trim();
        if source.is_empty() {
            return ImportTarget::External;
        }
        let importer_dir = dir_of(importer);

        // 1. Relative imports: ./foo, ../foo
        if source == "." || source == ".." || source.starts_with("./") || source.starts_with("../")
        {
            return match join_normalized(importer_dir, source).and_then(|base| self.probe(&base)) {
                Some(file) => ImportTarget::File(file),
                None => ImportTarget::Missing,
            };
        }

        // 2. tsconfig path aliases, using the nearest tsconfig above the importer.
        if let Some((config_dir, config)) = self.nearest_ts_config(importer_dir) {
            let base_dir = match config.base_url.as_deref() {
                None | Some("") | Some(".") | Some("./") => config_dir.to_string(),
                Some(base_url) => join_dirs(config_dir, base_url.trim_start_matches("./")),
            };
            let best = best_alias(&config.paths, source);
            let alias_matched = best.is_some();
            if let Some((targets, wildcard)) = best {
                // Each target in turn, until one is a file.
                for target in targets {
                    let mapped = target.replacen('*', wildcard, 1);
                    let candidate = join_normalized(&base_dir, &mapped);
                    if let Some(file) = candidate.and_then(|c| self.probe(&c)) {
                        return ImportTarget::File(file);
                    }
                }
            }
            // `baseUrl` alone lets you write `import "src/foo"`.
            if config.base_url.is_some() {
                let candidate = join_normalized(&base_dir, source);
                if let Some(file) = candidate.and_then(|c| self.probe(&c)) {
                    return ImportTarget::File(file);
                }
            }
            if alias_matched {
                return ImportTarget::Missing;
            }
        }

        // 3. Another package of the same repository, imported by its name.
        for package in &self.packages {
            let subpath = if source == package.name {
                ""
            } else if let Some(rest) = source.strip_prefix(&package.name) {
                match rest.strip_prefix('/') {
                    Some(subpath) => subpath,
                    None => continue, // `react-dom` is not inside `react`
                }
            } else {
                continue;
            };
            return match self.probe_package(package, subpath) {
                Some(file) => ImportTarget::File(file),
                None => ImportTarget::Missing,
            };
        }

        // 4. Anything else is a library from outside the project.
        ImportTarget::External
    }

    fn probe_package(&self, package: &Package, subpath: &str) -> Option<String> {
        let mut candidates: Vec<String> = Vec::new();
        if subpath.is_empty() {
            for entry in &package.entries {
                candidates.push(entry.clone());
                // Packages often point at build output (dist/index.js)
                // while the source lives in src/index.ts.
                for built in ["dist/", "lib/", "build/", "out/"] {
                    if let Some(rest) = entry.strip_prefix(built) {
                        candidates.push(format!("src/{rest}"));
                    }
                }
            }
            candidates.push("src/index".to_string());
            candidates.push("index".to_string());
        } else {
            candidates.push(subpath.to_string());
            candidates.push(format!("src/{subpath}"));
        }
        candidates
            .iter()
            .filter_map(|candidate| join_normalized(&package.dir, candidate))
            .find_map(|path| self.probe(&path))
    }

    /// Try `base` as written, then with each known extension.
    fn probe(&self, base: &str) -> Option<String> {
        if self.file_set.contains(base) {
            return Some(base.to_string());
        }
        for (compiled, sources) in COMPILED_TO_SOURCE {
            if let Some(stem) = base.strip_suffix(compiled) {
                // The import named a compiled extension. Only try the
                // matching source extensions; `foo.js.ts` is never right.
                return sources
                    .iter()
                    .map(|ext| format!("{stem}{ext}"))
                    .find(|candidate| self.file_set.contains(candidate));
            }
        }
        EXTENSION_PROBES
            .iter()
            .map(|ext| format!("{base}{ext}"))
            .find(|candidate| self.file_set.contains(candidate))
    }

    /// Walk up from `dir` to the first folder that has a tsconfig.
    fn nearest_ts_config(&self, dir: &str) -> Option<(&str, &TsConfig)> {
        let mut current = dir;
        loop {
            if let Some((key, config)) = self.ts_configs.get_key_value(current) {
                return Some((key.as_str(), config));
            }
            if current.is_empty() {
                return None;
            }
            current = dir_of(current);
        }
    }
}

fn parse_ts_config(json: &Value) -> TsConfig {
    let options = json.get("compilerOptions");
    let base_url = options
        .and_then(|o| o.get("baseUrl"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut paths = Vec::new();
    if let Some(map) = options
        .and_then(|o| o.get("paths"))
        .and_then(Value::as_object)
    {
        // Sorted on purpose, the same in every build: the first alias
        // that matches wins. See `json_order`.
        for (alias, targets) in crate::json_order::entries(map) {
            let targets: Vec<String> = targets
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            paths.push((alias.clone(), targets));
        }
    }
    TsConfig { base_url, paths }
}

/// Match an import against an alias such as `@/*`. Returns the text that
/// the `*` stands for (empty when the alias has no `*` and matches exactly).
/// The alias of `paths` that TypeScript uses for `source`, as its
/// resolver does (`MatchPatternOrExact` and `FindBestPatternMatch`): an
/// alias with no `*` that equals `source` wins; else, of the patterns that
/// match, the one with the longest text before its `*`; of two alike, the
/// first. Only that alias's targets are tried. Returns its targets and
/// the text the `*` stands for.
fn best_alias<'p, 's>(
    paths: &'p [(String, Vec<String>)],
    source: &'s str,
) -> Option<(&'p [String], &'s str)> {
    if let Some((_, targets)) = paths.iter().find(|(alias, _)| alias == source) {
        return Some((targets, ""));
    }
    let mut best: Option<(usize, &'p [String], &'s str)> = None;
    for (alias, targets) in paths {
        let Some(star) = alias.find('*') else {
            continue;
        };
        let Some(wildcard) = match_alias(alias, source) else {
            continue;
        };
        if best.is_none_or(|(longest, _, _)| star > longest) {
            best = Some((star, targets, wildcard));
        }
    }
    best.map(|(_, targets, wildcard)| (targets, wildcard))
}

fn match_alias<'a>(alias: &str, source: &'a str) -> Option<&'a str> {
    match alias.split_once('*') {
        None => (source == alias).then_some(""),
        Some((prefix, suffix)) => {
            if source.len() >= prefix.len() + suffix.len()
                && source.starts_with(prefix)
                && source.ends_with(suffix)
            {
                Some(&source[prefix.len()..source.len() - suffix.len()])
            } else {
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Path helpers. All paths are relative to the project root and use `/`.
// ---------------------------------------------------------------------------

/// `src/app/main.ts` -> `src/app`. A file at the root gives "".
pub fn dir_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(index) => &path[..index],
        None => "",
    }
}

pub(super) fn join_dirs(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

/// Join `dir` and `relative`, resolving `.` and `..`. Returns `None` when
/// the result would be outside the project.
pub(super) fn join_normalized(dir: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

// ---------------------------------------------------------------------------
// Reading JSON files that may contain comments (tsconfig.json usually does)
// ---------------------------------------------------------------------------

fn read_json(root: &Path, path: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(root.join(path)).ok()?;
    serde_json::from_str(&strip_jsonc(&raw))
        .or_else(|_| serde_json::from_str(&raw))
        .ok()
}

/// Remove `//` and `/* */` comments and trailing commas, leaving strings
/// untouched.
fn strip_jsonc(raw: &str) -> String {
    // Pass 1: remove comments.
    let mut without_comments = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            without_comments.push(c);
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    without_comments.push(escaped);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                without_comments.push(c);
            }
            ('/', Some('/')) => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        without_comments.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut previous = ' ';
                for skipped in chars.by_ref() {
                    if previous == '*' && skipped == '/' {
                        break;
                    }
                    previous = skipped;
                }
            }
            _ => without_comments.push(c),
        }
    }

    // Pass 2: remove a comma that is followed only by whitespace and then
    // `}` or `]`.
    let chars: Vec<char> = without_comments.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|ch| !ch.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver(files: &[&str]) -> TsJsResolver {
        TsJsResolver {
            file_set: files.iter().map(|f| f.to_string()).collect(),
            ts_configs: BTreeMap::new(),
            packages: Vec::new(),
        }
    }

    #[test]
    fn relative_imports_probe_extensions() {
        let r = resolver(&["src/a.ts", "src/lib/index.tsx", "src/config.ts"]);
        assert_eq!(
            r.resolve("./a", "src/main.ts"),
            ImportTarget::File("src/a.ts".into())
        );
        assert_eq!(
            r.resolve("./lib", "src/main.ts"),
            ImportTarget::File("src/lib/index.tsx".into())
        );
        assert_eq!(
            r.resolve("../a", "src/lib/x.ts"),
            ImportTarget::File("src/a.ts".into())
        );
        // `./config.js` written, `config.ts` on disk.
        assert_eq!(
            r.resolve("./config.js", "src/main.ts"),
            ImportTarget::File("src/config.ts".into())
        );
        assert_eq!(r.resolve("./nope", "src/main.ts"), ImportTarget::Missing);
        assert_eq!(
            r.resolve("../../../x", "src/main.ts"),
            ImportTarget::Missing
        );
        assert_eq!(r.resolve("react", "src/main.ts"), ImportTarget::External);
    }

    #[test]
    fn tsconfig_aliases_use_the_nearest_config() {
        let mut r = resolver(&["web/src/lib/db.ts", "api/src/lib/db.ts"]);
        let config = || TsConfig {
            base_url: None,
            paths: vec![("@/*".to_string(), vec!["./src/*".to_string()])],
        };
        r.ts_configs.insert("web".to_string(), config());
        r.ts_configs.insert("api".to_string(), config());
        assert_eq!(
            r.resolve("@/lib/db", "web/src/pages/home.tsx"),
            ImportTarget::File("web/src/lib/db.ts".into())
        );
        assert_eq!(
            r.resolve("@/lib/db", "api/src/server.ts"),
            ImportTarget::File("api/src/lib/db.ts".into())
        );
        assert_eq!(
            r.resolve("@/missing", "api/src/server.ts"),
            ImportTarget::Missing
        );
    }

    /// A resolver with one tsconfig at the root, holding `paths`.
    fn with_paths(files: &[&str], paths: &[(&str, &[&str])]) -> TsJsResolver {
        let mut r = resolver(files);
        let paths = paths
            .iter()
            .map(|(alias, targets)| {
                let targets = targets.iter().map(|t| t.to_string()).collect();
                (alias.to_string(), targets)
            })
            .collect();
        r.ts_configs.insert(
            String::new(),
            TsConfig {
                base_url: None,
                paths,
            },
        );
        r
    }

    #[test]
    fn the_alias_with_the_longest_prefix_wins_in_either_order() {
        let files = [
            "src/components/Button.ts",
            "src/ui/Button.ts",
            "src/lib/db.ts",
        ];
        let short: (&str, &[&str]) = ("@/*", &["./src/*"]);
        let long: (&str, &[&str]) = ("@/components/*", &["./src/ui/*"]);
        for paths in [[short, long], [long, short]] {
            let r = with_paths(&files, &paths);
            assert_eq!(
                r.resolve("@/components/Button", "src/main.ts"),
                ImportTarget::File("src/ui/Button.ts".into())
            );
            assert_eq!(
                r.resolve("@/lib/db", "src/main.ts"),
                ImportTarget::File("src/lib/db.ts".into())
            );
        }
    }

    #[test]
    fn an_exact_alias_wins_over_a_pattern() {
        let files = ["src/config/index.ts", "src/settings.ts"];
        let exact: (&str, &[&str]) = ("@config", &["./src/settings.ts"]);
        let pattern: (&str, &[&str]) = ("@conf*", &["./src/conf*"]);
        for paths in [[exact, pattern], [pattern, exact]] {
            let r = with_paths(&files, &paths);
            assert_eq!(
                r.resolve("@config", "src/main.ts"),
                ImportTarget::File("src/settings.ts".into())
            );
        }
    }

    #[test]
    fn an_alias_tries_its_next_target_when_the_first_is_no_file() {
        let r = with_paths(
            &["lib/shared/db.ts"],
            &[("@/*", &["./src/*", "./lib/shared/*"])],
        );
        assert_eq!(
            r.resolve("@/db", "src/main.ts"),
            ImportTarget::File("lib/shared/db.ts".into())
        );
        // The best alias's targets are all tried; a shorter alias is not.
        let r = with_paths(
            &["src/components/Missing.ts"],
            &[("@/*", &["./src/*"]), ("@/components/*", &["./ui/*"])],
        );
        assert_eq!(
            r.resolve("@/components/Missing", "src/main.ts"),
            ImportTarget::Missing
        );
    }

    #[test]
    fn workspace_packages_resolve_by_name() {
        let mut r = resolver(&["packages/core/src/index.ts", "packages/core/src/search.ts"]);
        r.packages.push(Package {
            name: "@acme/core".to_string(),
            dir: "packages/core".to_string(),
            entries: vec!["dist/index.js".to_string()],
        });
        assert_eq!(
            r.resolve("@acme/core", "packages/web/src/app.ts"),
            ImportTarget::File("packages/core/src/index.ts".into())
        );
        assert_eq!(
            r.resolve("@acme/core/search", "packages/web/src/app.ts"),
            ImportTarget::File("packages/core/src/search.ts".into())
        );
        assert_eq!(
            r.resolve("@acme/core-extra", "x.ts"),
            ImportTarget::External
        );
    }

    #[test]
    fn jsonc_comments_and_trailing_commas_are_removed() {
        let raw = r#"{
  // line comment
  "a": "http://x/*not a comment*/", /* block */
  "b": [1, 2,],
}"#;
        let value: Value = serde_json::from_str(&strip_jsonc(raw)).unwrap();
        assert_eq!(value["a"], "http://x/*not a comment*/");
        assert_eq!(value["b"][1], 2);
    }
}
