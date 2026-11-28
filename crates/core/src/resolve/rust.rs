//! Works out which file a Rust path leads to.
//!
//! `use crate::store::Store` names a module path (`crate::store`), not a
//! file path. Rust keeps the module `store` in `store.rs` or `store/mod.rs`,
//! inside the folder of the module that declares it. We follow those folder
//! rules. (`#[path = "..."]` attributes are not followed.)

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::tsjs::{dir_of, ImportTarget};

/// Where the first part of a path leads.
pub enum Start {
    /// A module of this project, given as its file.
    Module(String),
    /// A library from outside the project (`std`, `serde`, ...).
    External,
    Missing,
}

pub struct RustResolver {
    /// Every `.rs` file of the project.
    files: HashSet<String>,
    /// Crate name, written with `_`, to the file the crate starts in.
    crates: HashMap<String, String>,
}

impl RustResolver {
    pub fn load(root: &Path, paths: &[String]) -> RustResolver {
        let files: HashSet<String> = paths
            .iter()
            .filter(|p| p.ends_with(".rs"))
            .cloned()
            .collect();
        let mut sorted: Vec<&String> = files.iter().collect();
        sorted.sort();

        let mut crates = HashMap::new();
        // `main.rs` first, so that a crate with both files ends up at `lib.rs`.
        for start_file in ["src/main.rs", "src/lib.rs"] {
            for path in &sorted {
                let crate_dir = if path.as_str() == start_file {
                    ""
                } else if let Some(dir) = path.strip_suffix(&format!("/{start_file}")) {
                    dir
                } else {
                    continue;
                };
                let manifest =
                    std::fs::read_to_string(root.join(crate_dir).join("Cargo.toml")).ok();
                let (package, lib) = manifest.as_deref().map(cargo_names).unwrap_or((None, None));
                let folder_name = if crate_dir.is_empty() {
                    root.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                } else {
                    Some(last_part(crate_dir).to_string())
                };
                if let Some(name) = lib.or(package).or(folder_name) {
                    crates.insert(name.replace('-', "_"), path.to_string());
                }
            }
        }
        RustResolver { files, crates }
    }

    fn existing(&self, path: String) -> Option<String> {
        self.files.contains(&path).then_some(path)
    }

    /// The file of the module `name` declared in `file` with `mod name;`.
    pub fn child_module(&self, file: &str, name: &str) -> Option<String> {
        let dir = dir_of(file);
        let stem = last_part(file).trim_end_matches(".rs");
        let own = if matches!(stem, "mod" | "lib" | "main") {
            dir.to_string()
        } else {
            join(dir, stem)
        };
        // A file a crate starts in that is not called `lib.rs` or `main.rs`
        // (a test, an example, a file in `src/bin`) keeps its modules
        // beside it.
        let beside = self.parent_module(file).is_none().then(|| dir.to_string());
        [Some(own), beside]
            .into_iter()
            .flatten()
            .find_map(|folder| {
                self.existing(join(&folder, &format!("{name}.rs")))
                    .or_else(|| self.existing(join(&folder, &format!("{name}/mod.rs"))))
                    .filter(|found| found != file)
            })
    }

    /// The file of the module that `file` is declared in. `None` for the
    /// file a crate starts in.
    pub fn parent_module(&self, file: &str) -> Option<String> {
        let dir = dir_of(file);
        let stem = last_part(file).trim_end_matches(".rs");
        if matches!(stem, "lib" | "main") {
            return None;
        }
        // The folder this module's own file (or folder) sits in.
        let home = if stem == "mod" {
            if dir.is_empty() {
                return None;
            }
            dir_of(dir)
        } else {
            dir
        };
        let mut candidates = vec![
            join(home, "lib.rs"),
            join(home, "main.rs"),
            join(home, "mod.rs"),
        ];
        if !home.is_empty() {
            candidates.push(format!("{home}.rs"));
        }
        candidates
            .into_iter()
            .find(|path| path != file && self.files.contains(path))
    }

    fn crate_start(&self, file: &str) -> String {
        let mut current = file.to_string();
        for _ in 0..32 {
            match self.parent_module(&current) {
                Some(parent) => current = parent,
                None => break,
            }
        }
        current
    }

    /// Where a path that begins with `first` starts, as seen from `importer`.
    pub fn start(&self, first: &str, importer: &str) -> Start {
        match first {
            "crate" => Start::Module(self.crate_start(importer)),
            "self" => Start::Module(importer.to_string()),
            "super" => match self.parent_module(importer) {
                Some(parent) => Start::Module(parent),
                None => Start::Missing,
            },
            name => {
                if let Some(child) = self.child_module(importer, name) {
                    Start::Module(child)
                } else if let Some(start_file) = self.crates.get(name) {
                    Start::Module(start_file.clone())
                } else {
                    Start::External
                }
            }
        }
    }

    /// Follow `source` for as long as its parts name module files. Returns
    /// where that ended and how many parts were left over.
    fn walk(&self, source: &str, importer: &str) -> (Start, usize) {
        let parts: Vec<&str> = source.split("::").filter(|part| !part.is_empty()).collect();
        let Some(first) = parts.first() else {
            return (Start::Missing, 0);
        };
        let mut module = match self.start(first, importer) {
            Start::Module(file) => file,
            other => return (other, parts.len() - 1),
        };
        for (index, part) in parts.iter().enumerate().skip(1) {
            let next = match *part {
                "self" => Some(module.clone()),
                "super" => self.parent_module(&module),
                name => self.child_module(&module, name),
            };
            match next {
                Some(file) => module = file,
                None => return (Start::Module(module), parts.len() - index),
            }
        }
        (Start::Module(module), 0)
    }

    /// The file an import of the module path `source` leads to.
    ///
    /// Parts at the end that are not files (a module written inside its
    /// parent's file, or a type as in `use crate::model::Kind::*`) lead to
    /// the last file that was found.
    pub fn resolve(&self, source: &str, importer: &str) -> ImportTarget {
        match self.walk(source, importer).0 {
            Start::Module(file) => ImportTarget::File(file),
            Start::External => ImportTarget::External,
            Start::Missing => ImportTarget::Missing,
        }
    }

    /// Like `resolve`, but only when every part of `source` is a module file.
    pub fn resolve_module(&self, source: &str, importer: &str) -> Option<String> {
        match self.walk(source, importer) {
            (Start::Module(file), 0) => Some(file),
            _ => None,
        }
    }
}

/// The package name and the library name written in a `Cargo.toml`.
fn cargo_names(manifest: &str) -> (Option<String>, Option<String>) {
    let (mut package, mut lib) = (None, None);
    let mut section = "";
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let value = value.trim().trim_matches('"').to_string();
        match section {
            "[package]" => package = Some(value),
            "[lib]" => lib = Some(value),
            _ => {}
        }
    }
    (package, lib)
}

fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver() -> RustResolver {
        let paths: Vec<String> = [
            "src/lib.rs",
            "src/main.rs",
            "src/store.rs",
            "src/store/disk.rs",
            "src/model/mod.rs",
            "src/model/kind.rs",
            "tests/it.rs",
            "tests/common/mod.rs",
            "crates/extra-tools/src/lib.rs",
            "crates/extra-tools/src/fmt.rs",
        ]
        .iter()
        .map(|p| p.to_string())
        .collect();
        RustResolver::load(Path::new("/code/shop"), &paths)
    }

    fn file(path: &str) -> ImportTarget {
        ImportTarget::File(path.to_string())
    }

    #[test]
    fn module_paths() {
        let r = resolver();
        assert_eq!(
            r.resolve("crate::store", "src/model/kind.rs"),
            file("src/store.rs")
        );
        assert_eq!(
            r.resolve("crate::store::disk", "src/lib.rs"),
            file("src/store/disk.rs")
        );
        assert_eq!(
            r.resolve("crate::model::kind", "src/store.rs"),
            file("src/model/kind.rs")
        );
        assert_eq!(
            r.resolve("super", "src/store/disk.rs"),
            file("src/store.rs")
        );
        assert_eq!(
            r.resolve("super::super::model", "src/store/disk.rs"),
            file("src/model/mod.rs")
        );
        assert_eq!(
            r.resolve("self::kind", "src/model/mod.rs"),
            file("src/model/kind.rs")
        );
        assert_eq!(
            r.resolve("self::disk", "src/store.rs"),
            file("src/store/disk.rs")
        );
        assert_eq!(
            r.resolve("std::collections", "src/store.rs"),
            ImportTarget::External
        );
        assert_eq!(r.resolve("super", "src/lib.rs"), ImportTarget::Missing);
    }

    #[test]
    fn crates_by_name_and_test_files() {
        let r = resolver();
        // The crate's own name, used from a test file.
        assert_eq!(
            r.resolve("shop::store", "tests/it.rs"),
            file("src/store.rs")
        );
        assert_eq!(
            r.resolve("self::common", "tests/it.rs"),
            file("tests/common/mod.rs")
        );
        // Another crate of the same workspace. `-` in its name is `_` in code.
        assert_eq!(
            r.resolve("extra_tools::fmt", "src/store.rs"),
            file("crates/extra-tools/src/fmt.rs")
        );
    }

    #[test]
    fn a_type_at_the_end_leads_to_its_file() {
        let r = resolver();
        assert_eq!(
            r.resolve("crate::model::kind::Kind", "src/store.rs"),
            file("src/model/kind.rs")
        );
        assert_eq!(
            r.resolve_module("crate::model::kind::Kind", "src/store.rs"),
            None
        );
        assert_eq!(
            r.resolve_module("crate::model::kind", "src/store.rs"),
            Some("src/model/kind.rs".to_string())
        );
    }

    #[test]
    fn names_in_a_manifest() {
        let manifest = "[package]\nname = \"und-core\"\nversion = \"0.1.0\"\n\n[lib]\nname = \"und\"\n\n[dependencies]\nname = \"x\"\n";
        assert_eq!(
            cargo_names(manifest),
            (Some("und-core".to_string()), Some("und".to_string()))
        );
    }
}
