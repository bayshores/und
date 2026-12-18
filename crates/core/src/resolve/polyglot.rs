//! Import/include/using/require resolvers for polyglot languages:
//! C / C++, Java / Kotlin, C#, Ruby, PHP, and Swift.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use super::tsjs::{dir_of, join_dirs, join_normalized, ImportTarget};

// ---------------------------------------------------------------------------
// C and C++ (`#include "..."` and `#include <...>`)
// ---------------------------------------------------------------------------

const C_INCLUDE_ROOTS: &[&str] = &["include", "src", "inc", "headers"];

pub struct CCppResolver {
    files: HashSet<String>,
    /// File path list for suffix lookup when an include root is non-standard.
    all_c_files: Vec<String>,
}

impl CCppResolver {
    pub fn load(_root: &Path, paths: &[String]) -> Self {
        let mut files = HashSet::new();
        let mut all_c_files = Vec::new();
        for p in paths {
            if is_c_cpp_path(p) {
                files.insert(p.clone());
                all_c_files.push(p.clone());
            }
        }
        Self { files, all_c_files }
    }

    pub fn resolve(&self, source: &str, importer: &str) -> ImportTarget {
        let trimmed = source.trim();
        let (is_system, raw) =
            if let Some(inner) = trimmed.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
                (true, inner.trim())
            } else {
                (false, trimmed.trim_matches('"'))
            };
        if raw.is_empty() {
            return ImportTarget::External;
        }
        let normalized = raw.replace('\\', "/");

        // 1. Relative to the importing file's folder (standard for `#include "..."`).
        if !is_system {
            if let Some(rel) = join_normalized(dir_of(importer), &normalized) {
                if self.files.contains(&rel) {
                    return ImportTarget::File(rel);
                }
            }
        }

        // 2. Exact path from repo root, or under common include roots (`include/`, `src/`, ...),
        //    walking up from the importer's folder to repo root.
        let mut folder = dir_of(importer);
        loop {
            let direct = join_dirs(folder, &normalized);
            if self.files.contains(&direct) {
                return ImportTarget::File(direct);
            }
            for inc in C_INCLUDE_ROOTS {
                let candidate = join_dirs(&join_dirs(folder, inc), &normalized);
                if self.files.contains(&candidate) {
                    return ImportTarget::File(candidate);
                }
            }
            if folder.is_empty() {
                break;
            }
            folder = dir_of(folder);
        }

        // 3. Unique suffix match inside the project (for custom `-I` include directories).
        let suffix = format!("/{normalized}");
        let mut matches = self
            .all_c_files
            .iter()
            .filter(|p| p.as_str() == normalized || p.ends_with(&suffix));
        if let (Some(only), None) = (matches.next(), matches.next()) {
            return ImportTarget::File(only.clone());
        }

        if is_system {
            ImportTarget::External
        } else {
            ImportTarget::Missing
        }
    }
}

fn is_c_cpp_path(path: &str) -> bool {
    matches!(
        path.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx")
    )
}

// ---------------------------------------------------------------------------
// Java and Kotlin (`import com.example.shop.Cart;`, `import com.example.shop.*`)
// ---------------------------------------------------------------------------

pub struct JvmResolver {
    files: Vec<String>,
    folders: HashSet<String>,
    /// Top-level package roots that appear in the project (e.g. `com/example`).
    known_roots: HashSet<String>,
}

impl JvmResolver {
    pub fn load(_root: &Path, paths: &[String]) -> Self {
        let mut files = Vec::new();
        let mut folders = HashSet::new();
        let mut known_roots = HashSet::new();
        for p in paths {
            if p.ends_with(".java") || p.ends_with(".kt") || p.ends_with(".kts") {
                files.push(p.clone());
                let dir = dir_of(p);
                folders.insert(dir.to_string());
                for seg in dir.split('/').filter(|s| !s.is_empty()) {
                    known_roots.insert(seg.to_string());
                }
            }
        }
        Self {
            files,
            folders,
            known_roots,
        }
    }

    pub fn resolve(&self, source: &str, _importer: &str) -> ImportTarget {
        let raw = source.trim().trim_end_matches(';').trim();
        if raw.is_empty() {
            return ImportTarget::External;
        }
        let slash_path = raw.replace('.', "/");

        // 1. Exact class/file match (`com/example/Cart.java` or `.kt`).
        if let Some(found) = self.find_jvm_file(&slash_path) {
            return ImportTarget::File(found);
        }

        // 2. Wildcard package or folder match (`com/example/shop` -> folder).
        if let Some(folder) = self.find_jvm_folder(&slash_path) {
            return ImportTarget::Folder(folder);
        }

        // 3. Static member or nested class import (`com.example.Cart.create` -> `com/example/Cart.java`).
        if let Some((parent, _)) = slash_path.rsplit_once('/') {
            if let Some(found) = self.find_jvm_file(parent) {
                return ImportTarget::File(found);
            }
            if let Some(folder) = self.find_jvm_folder(parent) {
                return ImportTarget::Folder(folder);
            }
        }

        // Standard library prefixes are always external.
        let first = raw.split('.').next().unwrap_or("");
        if matches!(
            first,
            "java" | "javax" | "jakarta" | "kotlin" | "kotlinx" | "android" | "androidx"
        ) {
            return ImportTarget::External;
        }
        if self.known_roots.contains(first) {
            ImportTarget::Missing
        } else {
            ImportTarget::External
        }
    }

    fn find_jvm_file(&self, slash_path: &str) -> Option<String> {
        let suffixes = [
            format!("{slash_path}.java"),
            format!("{slash_path}.kt"),
            format!("{slash_path}.kts"),
        ];
        for suffix in &suffixes {
            let with_slash = format!("/{suffix}");
            if let Some(found) = self
                .files
                .iter()
                .find(|p| p.as_str() == suffix || p.ends_with(&with_slash))
            {
                return Some(found.clone());
            }
        }
        None
    }

    fn find_jvm_folder(&self, slash_path: &str) -> Option<String> {
        let with_slash = format!("/{slash_path}");
        self.folders
            .iter()
            .filter(|dir| dir.as_str() == slash_path || dir.ends_with(&with_slash))
            .max_by_key(|dir| dir.len())
            .cloned()
    }
}

// ---------------------------------------------------------------------------
// C# (`using MyApp.Services;`, `using Alias = MyApp.Services.Cart;`)
// ---------------------------------------------------------------------------

pub struct CSharpResolver {
    files: Vec<String>,
    folders: HashSet<String>,
    /// Namespace declared in files -> folder containing those files (populated
    /// when `facts.package` is known or via folder structure).
    namespace_dirs: HashMap<String, String>,
}

impl CSharpResolver {
    pub fn load(_root: &Path, paths: &[String]) -> Self {
        let mut files = Vec::new();
        let mut folders = HashSet::new();
        for p in paths {
            if p.ends_with(".cs") {
                files.push(p.clone());
                folders.insert(dir_of(p).to_string());
            }
        }
        Self {
            files,
            folders,
            namespace_dirs: HashMap::new(),
        }
    }

    pub fn register_namespace(&mut self, namespace: &str, dir: &str) {
        self.namespace_dirs
            .entry(namespace.to_string())
            .or_insert_with(|| dir.to_string());
    }

    pub fn resolve(&self, source: &str, _importer: &str) -> ImportTarget {
        let raw = source.trim();
        if raw.is_empty() {
            return ImportTarget::External;
        }
        if let Some(dir) = self.namespace_dirs.get(raw) {
            return ImportTarget::Folder(dir.clone());
        }

        let slash_path = raw.replace('.', "/");
        // Try full path, then dropping the leading project/root namespace segment
        // (e.g. `MyApp.Services` -> `Services` when files live in `Services/`).
        let mut candidate = slash_path.as_str();
        loop {
            let cs_file = format!("{candidate}.cs");
            let cs_suffix = format!("/{cs_file}");
            if let Some(found) = self.files.iter().find(|p| {
                p.eq_ignore_ascii_case(&cs_file)
                    || p.to_ascii_lowercase()
                        .ends_with(&cs_suffix.to_ascii_lowercase())
            }) {
                return ImportTarget::File(found.clone());
            }
            let dir_suffix = format!("/{candidate}");
            if let Some(folder) = self.folders.iter().find(|d| {
                d.eq_ignore_ascii_case(candidate)
                    || d.to_ascii_lowercase()
                        .ends_with(&dir_suffix.to_ascii_lowercase())
            }) {
                return ImportTarget::Folder(folder.clone());
            }
            match candidate.split_once('/') {
                Some((_, rest)) if !rest.is_empty() => candidate = rest,
                _ => break,
            }
        }

        ImportTarget::External
    }
}

// ---------------------------------------------------------------------------
// Ruby (`require`, `require_relative`, `load`)
// ---------------------------------------------------------------------------

const RUBY_ROOTS: &[&str] = &[
    "lib",
    "app",
    "app/models",
    "app/controllers",
    "app/services",
    "app/jobs",
    "src",
];

pub struct RubyResolver {
    files: HashSet<String>,
}

impl RubyResolver {
    pub fn load(_root: &Path, paths: &[String]) -> Self {
        let files = paths
            .iter()
            .filter(|p| p.ends_with(".rb"))
            .cloned()
            .collect();
        Self { files }
    }

    pub fn resolve(&self, source: &str, importer: &str) -> ImportTarget {
        let raw = source.trim();
        if raw.is_empty() {
            return ImportTarget::External;
        }
        let is_relative = raw.starts_with("./") || raw.starts_with("../");
        if is_relative {
            return match join_normalized(dir_of(importer), raw).and_then(|base| self.probe(&base)) {
                Some(file) => ImportTarget::File(file),
                None => ImportTarget::Missing,
            };
        }

        // Try importer dir, repo root, and standard Ruby load paths (`lib/`, `app/...`).
        let mut folder = dir_of(importer);
        loop {
            if let Some(found) = self.probe(&join_dirs(folder, raw)) {
                return ImportTarget::File(found);
            }
            for root in RUBY_ROOTS {
                if let Some(found) = self.probe(&join_dirs(&join_dirs(folder, root), raw)) {
                    return ImportTarget::File(found);
                }
            }
            if folder.is_empty() {
                break;
            }
            folder = dir_of(folder);
        }

        ImportTarget::External
    }

    fn probe(&self, base: &str) -> Option<String> {
        if self.files.contains(base) {
            return Some(base.to_string());
        }
        let with_ext = format!("{base}.rb");
        if self.files.contains(&with_ext) {
            return Some(with_ext);
        }
        None
    }
}

// ---------------------------------------------------------------------------
// PHP (`use App\Models\User;`, `require_once './helpers.php'`)
// ---------------------------------------------------------------------------

pub struct PhpResolver {
    files: HashSet<String>,
    all_php: Vec<String>,
    /// PSR-4 namespace prefix (with trailing `\`) -> project folder.
    psr4: Vec<(String, String)>,
}

impl PhpResolver {
    pub fn load(root: &Path, paths: &[String]) -> Self {
        let mut files = HashSet::new();
        let mut all_php = Vec::new();
        let mut psr4 = Vec::new();
        for p in paths {
            if p.ends_with(".php") {
                files.insert(p.clone());
                all_php.push(p.clone());
            } else if p == "composer.json" || p.ends_with("/composer.json") {
                if let Ok(raw) = std::fs::read_to_string(root.join(p)) {
                    if let Ok(json) = serde_json::from_str::<Value>(&raw) {
                        let base = dir_of(p);
                        for section in ["autoload", "autoload-dev"] {
                            if let Some(map) = json
                                .get(section)
                                .and_then(|s| s.get("psr-4"))
                                .and_then(Value::as_object)
                            {
                                for (prefix, target) in map {
                                    let dir_str = match target {
                                        Value::String(s) => Some(s.as_str()),
                                        Value::Array(arr) => arr.first().and_then(Value::as_str),
                                        _ => None,
                                    };
                                    if let Some(dir_str) = dir_str {
                                        let dir_clean = dir_str.trim_matches('/');
                                        let full = join_dirs(base, dir_clean);
                                        psr4.push((prefix.clone(), full));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        psr4.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        Self {
            files,
            all_php,
            psr4,
        }
    }

    pub fn resolve(&self, source: &str, importer: &str) -> ImportTarget {
        let raw = source.trim();
        if raw.is_empty() {
            return ImportTarget::External;
        }

        // File path (`require` / `include`) when it ends with `.php` or contains `/`.
        if raw.ends_with(".php") || raw.contains('/') {
            let clean = raw.trim_start_matches('/');
            if let Some(rel) = join_normalized(dir_of(importer), clean) {
                if self.files.contains(&rel) {
                    return ImportTarget::File(rel);
                }
            }
            if self.files.contains(clean) {
                return ImportTarget::File(clean.to_string());
            }
            let suffix = format!("/{clean}");
            if let Some(found) = self.all_php.iter().find(|p| p.ends_with(&suffix)) {
                return ImportTarget::File(found.clone());
            }
            return ImportTarget::Missing;
        }

        // Namespace `use App\Models\User`
        let fqcn = raw.trim_start_matches('\\');
        // 1. PSR-4 autoload mappings from `composer.json`.
        for (prefix, dir) in &self.psr4 {
            if let Some(rest) = fqcn.strip_prefix(prefix.as_str()) {
                let candidate = format!("{}.php", join_dirs(dir, &rest.replace('\\', "/")));
                if self.files.contains(&candidate) {
                    return ImportTarget::File(candidate);
                }
            }
        }

        // 2. Direct / suffix path matching (`App/Models/User.php`, `app/Models/User.php`, `src/Models/User.php`).
        let slash_path = fqcn.replace('\\', "/");
        let mut candidate = slash_path.as_str();
        loop {
            let php_file = format!("{candidate}.php");
            if self.files.contains(&php_file) {
                return ImportTarget::File(php_file);
            }
            for root in ["app", "src", "lib"] {
                let under = format!("{root}/{php_file}");
                if self.files.contains(&under) {
                    return ImportTarget::File(under);
                }
            }
            let lower_suffix = format!("/{php_file}").to_ascii_lowercase();
            if let Some(found) = self.all_php.iter().find(|p| {
                p.to_ascii_lowercase().ends_with(&lower_suffix) || p.eq_ignore_ascii_case(&php_file)
            }) {
                return ImportTarget::File(found.clone());
            }
            match candidate.split_once('/') {
                Some((_, rest)) if !rest.is_empty() => candidate = rest,
                _ => break,
            }
        }

        ImportTarget::External
    }
}

// ---------------------------------------------------------------------------
// Swift (`import MyTarget`)
// ---------------------------------------------------------------------------

pub struct SwiftResolver {
    folders: HashSet<String>,
}

impl SwiftResolver {
    pub fn load(_root: &Path, paths: &[String]) -> Self {
        let folders = paths
            .iter()
            .filter(|p| p.ends_with(".swift"))
            .map(|p| dir_of(p).to_string())
            .collect();
        Self { folders }
    }

    pub fn resolve(&self, source: &str, _importer: &str) -> ImportTarget {
        let module = source.trim().split('.').next().unwrap_or("");
        if module.is_empty() {
            return ImportTarget::External;
        }
        let suffix = format!("/{module}");
        if let Some(folder) = self
            .folders
            .iter()
            .find(|dir| dir.as_str() == module || dir.ends_with(&suffix))
        {
            return ImportTarget::Folder(folder.clone());
        }
        ImportTarget::External
    }
}
