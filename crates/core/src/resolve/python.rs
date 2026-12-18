//! Works out which file a Python import leads to.
//!
//! `from shop.cart import Cart` names a module path (`shop.cart`), not a
//! file path. Python finds the file by looking in a list of folders. We do
//! not know that list, so we try the folders it most often contains: every
//! folder above the importing file, and a `src` (or similar) folder inside
//! each of those.

use std::collections::HashSet;
use std::path::Path;

use super::tsjs::{dir_of, join_dirs, join_normalized, ImportTarget};

/// Folder names that projects commonly use as the place Python looks in.
const SOURCE_ROOTS: &[&str] = &["src", "lib", "python", "app", "modules"];

pub struct PythonResolver {
    /// Every `.py` file of the project.
    files: HashSet<String>,
    /// Names that can be the first part of an import that stays inside the
    /// project: every folder that holds Python files, and every module.
    known_names: HashSet<String>,
    /// Set when the scanned folder is itself a Python package (it has an
    /// `__init__.py`). Its files then import each other through the
    /// folder's own name: inside the folder `shop`, `shop.cart` is
    /// `cart.py`.
    root_package: Option<String>,
}

impl PythonResolver {
    pub fn load(root: &Path, paths: &[String]) -> PythonResolver {
        let mut files = HashSet::new();
        let mut known_names = HashSet::new();
        for path in paths.iter().filter(|path| path.ends_with(".py")) {
            files.insert(path.clone());
            let mut parts: Vec<&str> = path.split('/').collect();
            if let Some(file_name) = parts.pop() {
                known_names.insert(file_name.trim_end_matches(".py").to_string());
            }
            known_names.extend(parts.into_iter().map(str::to_string));
        }
        let root_package = if files.contains("__init__.py") {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        } else {
            None
        };
        PythonResolver {
            files,
            known_names,
            root_package,
        }
    }

    /// `source` is the module as written: `a.b`, `.sibling`, `..` and so on.
    pub fn resolve(&self, source: &str, importer: &str) -> ImportTarget {
        self.resolve_with_roots(source, importer, &[])
    }

    /// Like `resolve`, also checking any local directories dynamically added to
    /// `sys.path` in the importing file (for example `sys.path.insert(0, "helpers")`).
    pub fn resolve_with_roots(
        &self,
        source: &str,
        importer: &str,
        extra_roots: &[String],
    ) -> ImportTarget {
        let dots = source.chars().take_while(|c| *c == '.').count();
        let parts: Vec<&str> = source[dots..]
            .split('.')
            .filter(|p| !p.is_empty())
            .collect();

        if dots > 0 {
            // A relative import: one dot is the importing file's own
            // folder, each further dot goes one folder up.
            let mut base = dir_of(importer);
            for _ in 1..dots {
                base = dir_of(base);
            }
            return match self.module_file(base, &parts) {
                Some(path) => ImportTarget::File(path),
                None => ImportTarget::Missing,
            };
        }

        let Some(first) = parts.first() else {
            return ImportTarget::Missing;
        };

        if self.root_package.as_deref() == Some(*first) {
            return match self.module_file("", &parts[1..]) {
                Some(path) => ImportTarget::File(path),
                None => ImportTarget::Missing,
            };
        }

        // Try the importing file's folder, then each folder above it. At
        // every level also look inside `src`, its cousins, and any `sys.path`
        // directories declared by the importing file.
        let mut folder = dir_of(importer);
        loop {
            if let Some(path) = self.module_file(folder, &parts) {
                return ImportTarget::File(path);
            }
            for root in extra_roots {
                if let Some(path) =
                    join_normalized(folder, root).and_then(|dir| self.module_file(&dir, &parts))
                {
                    return ImportTarget::File(path);
                }
            }
            for root in SOURCE_ROOTS {
                if let Some(path) = self.module_file(&join_dirs(folder, root), &parts) {
                    return ImportTarget::File(path);
                }
            }
            if folder.is_empty() {
                break;
            }
            folder = dir_of(folder);
        }

        if self.known_names.contains(*first) {
            ImportTarget::Missing
        } else {
            ImportTarget::External
        }
    }

    /// The file for module `parts` inside `folder`: either `a/b.py` or the
    /// package file `a/b/__init__.py`.
    fn module_file(&self, folder: &str, parts: &[&str]) -> Option<String> {
        let module = join_dirs(folder, &parts.join("/"));
        let candidates = if module.is_empty() {
            vec!["__init__.py".to_string()]
        } else {
            vec![format!("{module}.py"), format!("{module}/__init__.py")]
        };
        candidates
            .into_iter()
            .find(|path| self.files.contains(path))
    }
}

/// `from a.b import c` may import the module `a.b.c` instead of a name
/// defined in `a.b`. This builds that longer module path.
pub fn submodule_source(source: &str, name: &str) -> String {
    if source.ends_with('.') {
        format!("{source}{name}")
    } else {
        format!("{source}.{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver() -> PythonResolver {
        let paths: Vec<String> = [
            "main.py",
            "shop/__init__.py",
            "shop/cart.py",
            "shop/pay/__init__.py",
            "shop/pay/card.py",
            "tests/test_cart.py",
            "service/src/worker/jobs.py",
            "service/run.py",
        ]
        .iter()
        .map(|p| p.to_string())
        .collect();
        PythonResolver::load(Path::new("/code/project"), &paths)
    }

    fn file(path: &str) -> ImportTarget {
        ImportTarget::File(path.to_string())
    }

    #[test]
    fn absolute_imports() {
        let r = resolver();
        assert_eq!(r.resolve("shop.cart", "main.py"), file("shop/cart.py"));
        assert_eq!(r.resolve("shop", "main.py"), file("shop/__init__.py"));
        assert_eq!(
            r.resolve("shop.pay.card", "tests/test_cart.py"),
            file("shop/pay/card.py")
        );
        assert_eq!(
            r.resolve("worker.jobs", "service/run.py"),
            file("service/src/worker/jobs.py")
        );
        assert_eq!(r.resolve("os.path", "main.py"), ImportTarget::External);
        assert_eq!(r.resolve("shop.missing", "main.py"), ImportTarget::Missing);
    }

    #[test]
    fn relative_imports() {
        let r = resolver();
        assert_eq!(
            r.resolve(".cart", "shop/pay/__init__.py"),
            ImportTarget::Missing
        );
        assert_eq!(
            r.resolve(".card", "shop/pay/__init__.py"),
            file("shop/pay/card.py")
        );
        assert_eq!(
            r.resolve("..cart", "shop/pay/card.py"),
            file("shop/cart.py")
        );
        assert_eq!(
            r.resolve(".", "shop/pay/card.py"),
            file("shop/pay/__init__.py")
        );
        assert_eq!(
            r.resolve("..", "shop/pay/card.py"),
            file("shop/__init__.py")
        );
        assert_eq!(submodule_source(".", "card"), ".card");
        assert_eq!(submodule_source("shop", "cart"), "shop.cart");
    }

    #[test]
    fn the_scanned_folder_can_be_the_package() {
        let paths: Vec<String> = ["__init__.py", "cart.py", "pay/__init__.py", "pay/card.py"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        let r = PythonResolver::load(Path::new("/code/shop"), &paths);
        assert_eq!(r.resolve("shop.cart", "pay/card.py"), file("cart.py"));
        assert_eq!(r.resolve("shop.pay.card", "cart.py"), file("pay/card.py"));
        assert_eq!(r.resolve("shop", "cart.py"), file("__init__.py"));
        assert_eq!(r.resolve("shop.nothing", "cart.py"), ImportTarget::Missing);
    }

    #[test]
    fn resolves_extra_sys_path_roots_including_parent_dirs() {
        let paths: Vec<String> = [
            "notebooks/analysis.ipynb",
            "helpers/charts.py",
            "modules/metrics.py",
            "utils.py",
        ]
        .iter()
        .map(|p| p.to_string())
        .collect();
        let r = PythonResolver::load(Path::new("/code/ds"), &paths);
        assert_eq!(
            r.resolve_with_roots("charts", "notebooks/analysis.ipynb", &["../helpers".into()]),
            file("helpers/charts.py")
        );
        assert_eq!(
            r.resolve_with_roots("utils", "notebooks/analysis.ipynb", &["..".into()]),
            file("utils.py")
        );
        assert_eq!(
            r.resolve("metrics", "notebooks/analysis.ipynb"),
            file("modules/metrics.py")
        );
        assert_eq!(
            r.resolve_with_roots(
                "missing_pkg",
                "notebooks/analysis.ipynb",
                &["../../outside".into()],
            ),
            ImportTarget::External
        );
    }
}
