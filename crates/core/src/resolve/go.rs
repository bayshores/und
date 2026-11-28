//! Works out which folder a Go import leads to.
//!
//! `import "example.com/shop/store"` names a package, and a package is a
//! folder. The `go.mod` file says which import path the project's own
//! folders start with (`module example.com/shop`).

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use super::tsjs::{dir_of, ImportTarget};

pub struct GoResolver {
    /// Folders that hold `.go` files.
    folders: HashSet<String>,
    /// (import path written in a `go.mod`, folder of that `go.mod`),
    /// longest import path first.
    modules: Vec<(String, String)>,
}

impl GoResolver {
    pub fn load(root: &Path, paths: &[String]) -> GoResolver {
        let folders: HashSet<String> = paths
            .iter()
            .filter(|p| p.ends_with(".go"))
            .map(|p| dir_of(p).to_string())
            .collect();

        // A `go.mod` can sit in any folder above the Go files.
        let mut candidates: BTreeSet<String> = BTreeSet::new();
        for folder in &folders {
            let mut current = folder.as_str();
            loop {
                candidates.insert(current.to_string());
                if current.is_empty() {
                    break;
                }
                current = dir_of(current);
            }
        }
        let mut modules = Vec::new();
        for folder in candidates {
            let Ok(text) = std::fs::read_to_string(root.join(&folder).join("go.mod")) else {
                continue;
            };
            if let Some(module) = module_path(&text) {
                modules.push((module, folder));
            }
        }
        modules.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.cmp(b)));
        GoResolver { folders, modules }
    }

    pub fn resolve(&self, source: &str, _importer: &str) -> ImportTarget {
        for (module, folder) in &self.modules {
            let rest = if source == module {
                ""
            } else if let Some(rest) = source
                .strip_prefix(module.as_str())
                .and_then(|r| r.strip_prefix('/'))
            {
                rest
            } else {
                continue;
            };
            let target = join(folder, rest);
            return if self.folders.contains(&target) {
                ImportTarget::Folder(target)
            } else {
                ImportTarget::Missing
            };
        }

        // No `go.mod` was found. An import whose path starts with a website
        // name and ends with one of our folders is taken to be that folder.
        let first = source.split('/').next().unwrap_or("");
        if self.modules.is_empty() && first.contains('.') {
            let matching = self
                .folders
                .iter()
                .filter(|folder| !folder.is_empty() && source.ends_with(&format!("/{folder}")))
                .max_by_key(|folder| folder.len());
            if let Some(folder) = matching {
                return ImportTarget::Folder(folder.clone());
            }
        }
        ImportTarget::External
    }
}

/// The import path on the `module` line of a `go.mod` file.
fn module_path(go_mod: &str) -> Option<String> {
    go_mod.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("module")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let path = rest.trim().trim_matches('"');
        (!path.is_empty()).then(|| path.to_string())
    })
}

/// The name Go code uses for a package when the import gives none and we
/// cannot read the package itself: the last part of its import path.
/// `example.com/yaml/v3` and `gopkg.in/yaml.v3` are both `yaml`.
pub fn default_package_name(source: &str) -> &str {
    let mut parts = source.rsplit('/');
    let last = parts.next().unwrap_or(source);
    let is_version = |part: &str| {
        part.len() > 1 && part.starts_with('v') && part[1..].chars().all(|c| c.is_ascii_digit())
    };
    let name = if is_version(last) {
        parts.next().unwrap_or(last)
    } else {
        last
    };
    match name.rsplit_once('.') {
        Some((before, after)) if is_version(after) => before,
        _ => name,
    }
}

fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_without_a_go_mod_file() {
        let paths: Vec<String> = ["main.go", "store/store.go", "internal/pay/card.go"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        let r = GoResolver::load(Path::new("/this/folder/does/not/exist"), &paths);
        let folder = |path: &str| ImportTarget::Folder(path.to_string());
        assert_eq!(
            r.resolve("example.com/shop/store", "main.go"),
            folder("store")
        );
        assert_eq!(
            r.resolve("example.com/shop/internal/pay", "main.go"),
            folder("internal/pay")
        );
        assert_eq!(r.resolve("fmt", "main.go"), ImportTarget::External);
        assert_eq!(
            r.resolve("github.com/other/thing", "main.go"),
            ImportTarget::External
        );
    }

    #[test]
    fn module_line_and_package_names() {
        assert_eq!(
            module_path("// comment\nmodule example.com/shop\n\ngo 1.22\n"),
            Some("example.com/shop".to_string())
        );
        assert_eq!(module_path("go 1.22\n"), None);
        assert_eq!(default_package_name("example.com/shop/store"), "store");
        assert_eq!(default_package_name("example.com/yaml/v3"), "yaml");
        assert_eq!(default_package_name("gopkg.in/yaml.v3"), "yaml");
        assert_eq!(default_package_name("fmt"), "fmt");
    }
}
