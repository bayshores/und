//! Links the facts of all files into one graph.
//!
//! Extraction only knows what one file says: "this file imports `./utils`"
//! and "this function calls `add`". This step works out which file
//! `./utils` is and which `add` is meant.
//!
//! Every edge gets a confidence:
//!
//! - `exact`: we followed an import, the scope, or a written type and found
//!   the target.
//! - `inferred`: we do not know the object a method is called on, but
//!   exactly one method with that name is in sight (in the same file, or
//!   in a file this one imports from). We linked to it without proof.
//!
//! If a name has two or more possible targets and no proof, we make NO edge.
//! A missing edge is better than a wrong one.

pub mod go;
pub(crate) mod http;
pub mod polyglot;
pub mod python;
pub mod rust;
pub mod tsjs;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::lang::{is_test_path, FileClass, Lang};
use crate::model::{
    Confidence, DataAccess, DataShape, DataUse, DefKind, Edge, EdgeKind, FileFacts, Graph,
    ImportKind, Node, NodeKind, Ref, RefKind,
};
use go::GoResolver;
use polyglot::{
    CCppResolver, CSharpResolver, JvmResolver, PhpResolver, RubyResolver, SwiftResolver,
};
use python::PythonResolver;
use rust::{RustResolver, Start};
use tsjs::{dir_of, ImportTarget, TsJsResolver};

/// One file of the project, ready for linking.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    pub path: String,
    pub class: FileClass,
    /// `Some` for source files in a supported language.
    pub facts: Option<FileFacts>,
    /// Exact line count of the file when read during scan.
    pub loc: Option<u32>,
}

/// Counts that show how much of the code we managed to link.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LangStats {
    pub files: usize,
    pub symbols: usize,
    /// Imports of project files that we found.
    pub imports_resolved: usize,
    /// Imports that point inside the project but matched no file.
    pub imports_missing: usize,
    /// Imports of outside libraries.
    pub imports_external: usize,
    pub refs_exact: usize,
    pub refs_inferred: usize,
    /// Two or more possible targets, so no edge was made.
    pub refs_ambiguous: usize,
    /// Not linked, although the project defines something with that name.
    /// These are the references we may have missed. Includes the ambiguous
    /// ones.
    pub refs_unlinked: usize,
    /// No definition with that name in this project (library calls,
    /// built-ins, variables).
    pub refs_outside: usize,
}

impl LangStats {
    /// Of the imports that point inside the project, the share we found.
    pub fn import_rate(&self) -> Option<f64> {
        rate(self.imports_resolved, self.imports_missing)
    }

    /// Of the references whose name the project defines, the share we
    /// linked. This is a strict measure: a call to a library function that
    /// happens to share a name with a project function counts against it.
    pub fn ref_rate(&self) -> Option<f64> {
        rate(self.refs_exact + self.refs_inferred, self.refs_unlinked)
    }
}

fn rate(good: usize, bad: usize) -> Option<f64> {
    let total = good + bad;
    (total > 0).then(|| good as f64 * 100.0 / total as f64)
}

/// Language name -> its counts.
pub type ResolveStats = BTreeMap<String, LangStats>;

/// A reference we did not link although the project defines that name.
/// Listed by `und scan --unlinked` to help improve the linker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnlinkedRef {
    pub path: String,
    pub line: u32,
    /// The reference as written, e.g. `store.save` or `add`.
    pub text: String,
    pub ambiguous: bool,
}

/// Everything `build_graph` produces.
pub struct Linked {
    pub graph: Graph,
    pub stats: ResolveStats,
    pub unlinked: Vec<UnlinkedRef>,
}

/// A definition, addressed as (index of its file, index inside that file).
type DefRef = (usize, usize);

/// What a name means at one place in one file.
enum Lookup {
    Def(DefRef),
    /// The name is a whole imported module: `import * as utils from "./utils"`.
    Namespace(usize),
    /// The name is an imported Go package. The number is its place in
    /// `Linker::packages`.
    Package(usize),
    /// Imported from a project file, but it is not a function or class
    /// there (for example a constant).
    ImportedValue,
    /// Imported from an outside library.
    External,
    NotFound,
}

#[derive(Clone, Copy)]
enum Outcome {
    Linked(DefRef, Confidence),
    Ambiguous,
    /// Not linked, and we cannot tell whether it is project code.
    Outside,
    /// Proven to be outside the project: the name was imported from a
    /// library, or it is built into the language.
    Library,
}

/// Method names that exist on built-in objects. For a call like `x.map()`
/// where we do not know what `x` is, a project method that happens to be
/// called `map` is almost never the real target.
const BUILTIN_METHOD_NAMES: &[&str] = &[
    "add",
    "all",
    "append",
    "apply",
    "bind",
    "call",
    "catch",
    "clear",
    "close",
    "concat",
    "delete",
    "emit",
    "entries",
    "error",
    "every",
    "filter",
    "finally",
    "find",
    "forEach",
    "format",
    "get",
    "has",
    "includes",
    "indexOf",
    "info",
    "join",
    "json",
    "keys",
    "log",
    "map",
    "match",
    "next",
    "off",
    "on",
    "once",
    "open",
    "parse",
    "pop",
    "push",
    "read",
    "reduce",
    "remove",
    "replace",
    "resolve",
    "reject",
    "send",
    "set",
    "shift",
    "slice",
    "some",
    "sort",
    "split",
    "start",
    "stop",
    "test",
    "then",
    "toString",
    "trim",
    "update",
    "values",
    "warn",
    "write",
    // Python
    "acquire",
    "capitalize",
    "copy",
    "count",
    "critical",
    "debug",
    "decode",
    "dump",
    "dumps",
    "encode",
    "endswith",
    "exception",
    "exists",
    "extend",
    "fileno",
    "findall",
    "flush",
    "group",
    "groups",
    "index",
    "insert",
    "isalpha",
    "isdigit",
    "isoformat",
    "items",
    "load",
    "loads",
    "lower",
    "lstrip",
    "mkdir",
    "pack",
    "partition",
    "popitem",
    "read_text",
    "readline",
    "readlines",
    "release",
    "rsplit",
    "rstrip",
    "search",
    "seek",
    "setdefault",
    "sleep",
    "splitlines",
    "startswith",
    "strip",
    "sub",
    "tell",
    "title",
    "unpack",
    "upper",
    "wait",
    "warning",
    "write_text",
];

/// Functions that exist in every Python file without an import.
const PYTHON_BUILTINS: &[&str] = &[
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "breakpoint",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "compile",
    "complex",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "eval",
    "exec",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "globals",
    "hasattr",
    "hash",
    "help",
    "hex",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "locals",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
];

/// Method names of Rust's standard library, treated like the names above.
const RUST_STD_METHOD_NAMES: &[&str] = &[
    "and_then",
    "any",
    "as_bytes",
    "as_deref",
    "as_mut",
    "as_path",
    "as_ref",
    "as_slice",
    "as_str",
    "borrow",
    "borrow_mut",
    "chars",
    "clone",
    "cloned",
    "cmp",
    "collect",
    "contains",
    "contains_key",
    "copied",
    "default",
    "deref",
    "drain",
    "drop",
    "ends_with",
    "entry",
    "enumerate",
    "eq",
    "expect",
    "extension",
    "file_name",
    "filter_map",
    "find_map",
    "first",
    "flat_map",
    "flatten",
    "fmt",
    "fold",
    "from",
    "from_str",
    "get_mut",
    "hash",
    "into",
    "into_iter",
    "is_dir",
    "is_empty",
    "is_err",
    "is_file",
    "is_none",
    "is_ok",
    "is_some",
    "iter",
    "iter_mut",
    "last",
    "len",
    "lines",
    "lock",
    "map_err",
    "max",
    "min",
    "new",
    "ok",
    "ok_or",
    "or_default",
    "or_else",
    "or_insert",
    "or_insert_with",
    "partial_cmp",
    "peek",
    "position",
    "push_str",
    "read_to_string",
    "retain",
    "rev",
    "rsplit",
    "skip",
    "sort_by",
    "sort_by_key",
    "split_once",
    "starts_with",
    "strip_prefix",
    "strip_suffix",
    "sum",
    "take",
    "to_owned",
    "to_path_buf",
    "to_str",
    "to_string",
    "to_string_lossy",
    "to_vec",
    "trim_end",
    "trim_start",
    "truncate",
    "try_from",
    "try_into",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "with_capacity",
    "write_all",
    "zip",
];

/// The same for Go's standard library.
const GO_STD_METHOD_NAMES: &[&str] = &[
    "Add", "As", "Bytes", "Close", "Done", "Err", "Error", "Flush", "Get", "Is", "Len", "Less",
    "Lock", "Next", "RLock", "RUnlock", "Read", "Reset", "Scan", "Seek", "Set", "String", "Swap",
    "Sync", "Unlock", "Unwrap", "Wait", "Write",
];

fn is_builtin_method(name: &str) -> bool {
    BUILTIN_METHOD_NAMES.contains(&name)
        || RUST_STD_METHOD_NAMES.contains(&name)
        || GO_STD_METHOD_NAMES.contains(&name)
}

/// Functions and type conversions that exist in every Go file without an
/// import.
const GO_BUILTINS: &[&str] = &[
    "append", "bool", "byte", "cap", "clear", "close", "complex", "copy", "delete", "error",
    "float32", "float64", "imag", "int", "int16", "int32", "int64", "int8", "len", "make", "max",
    "min", "new", "panic", "print", "println", "real", "recover", "rune", "string", "uint",
    "uint16", "uint32", "uint64", "uint8", "uintptr",
];

/// Types that exist in every Rust file without an import.
const RUST_BUILTIN_TYPES: &[&str] = &[
    "Box", "Option", "Result", "String", "Vec", "bool", "char", "f32", "f64", "i128", "i16", "i32",
    "i64", "i8", "isize", "str", "u128", "u16", "u32", "u64", "u8", "usize",
];

/// Types that exist in every TypeScript and JavaScript file.
const JS_BUILTIN_TYPES: &[&str] = &[
    "AbortController",
    "Array",
    "ArrayBuffer",
    "Blob",
    "Buffer",
    "Date",
    "Document",
    "Element",
    "Error",
    "Event",
    "File",
    "FormData",
    "Function",
    "HTMLElement",
    "Headers",
    "Map",
    "Object",
    "Promise",
    "RegExp",
    "Request",
    "Response",
    "Set",
    "TextDecoder",
    "TextEncoder",
    "URL",
    "URLSearchParams",
    "Uint8Array",
    "WeakMap",
    "WeakSet",
    "bigint",
    "boolean",
    "number",
    "string",
    "symbol",
];

/// Languages that share call/type/method namespaces when looking for a name
/// across the project: JS/TS/Vue/Svelte/Astro call each other, notebooks run
/// Python, C/C++ share headers, and Java/Kotlin interoperate on the JVM.
fn family(lang: Lang) -> Lang {
    match lang {
        Lang::JavaScript | Lang::Vue | Lang::Svelte | Lang::Astro => Lang::TypeScript,
        Lang::Notebook => Lang::Python,
        Lang::Cpp => Lang::C,
        Lang::Kotlin => Lang::Java,
        other => other,
    }
}

/// Languages whose files inside the same folder (or project-wide for SQL)
/// share top-level symbols without requiring an explicit import statement.
fn uses_folder_packages(lang: Lang) -> bool {
    matches!(
        family(lang),
        Lang::Go | Lang::Java | Lang::CSharp | Lang::Swift | Lang::Sql
    )
}

fn package_key(lang: Lang, path: &str) -> (Lang, &str) {
    let fam = family(lang);
    if fam == Lang::Sql {
        (Lang::Sql, "")
    } else {
        (fam, dir_of(path))
    }
}

/// What we know about the type written for a variable.
enum TypeOf {
    /// A type of this project.
    Def(DefRef),
    /// A type from a library or from the language itself.
    External,
    Unknown,
}

/// Can a definition of this kind have methods?
fn holds_methods(kind: DefKind) -> bool {
    matches!(
        kind,
        DefKind::Class | DefKind::Interface | DefKind::Enum | DefKind::Type
    )
}

/// Where a path such as `crate::store` or `shop` (a Go package) ends.
enum PathEnd {
    /// A module, given as its file.
    Module(usize),
    /// A Go package, as its place in `Linker::packages`.
    Package(usize),
    Type(DefRef),
    External,
}

struct Linker<'a> {
    files: &'a [ProjectFile],
    index_of: HashMap<&'a str, usize>,
    /// `def_ids[file][def]` is the graph id of that definition.
    def_ids: Vec<Vec<String>>,
    /// `import_targets[file][import]` is where that import leads.
    import_targets: Vec<Vec<ImportTarget>>,
    /// Per file: (enclosing definition, name) -> definition. Methods are in
    /// `members`, everything else in `scopes`.
    scopes: Vec<HashMap<(Option<usize>, &'a str), usize>>,
    members: Vec<HashMap<(Option<usize>, &'a str), usize>>,
    /// Per file: local name -> (import index, name index) that binds it.
    bindings: Vec<HashMap<&'a str, (usize, usize)>>,
    /// Per file: (import index, name index) -> the file of the module that
    /// name stands for. Python's `from shop import cart` can import the
    /// module `shop/cart.py` instead of a name defined in `shop`.
    submodules: Vec<HashMap<(usize, usize), usize>>,
    /// (language, method name) -> every method with that name.
    methods_by_name: HashMap<(Lang, &'a str), Vec<DefRef>>,
    /// Names of the project's functions and classes (callable as `name()`),
    /// per language.
    function_names: HashSet<(Lang, &'a str)>,
    /// Names of the project's methods (callable as `object.name()`).
    method_names: HashSet<(Lang, &'a str)>,
    /// Per file: the files it can see, because it imports them or
    /// something defined in them.
    reach: Vec<HashSet<usize>>,
    resolvers: &'a Resolvers,
    /// Language-scoped packages (Go folders, JVM packages, C# namespaces,
    /// Swift targets, SQL project schemas). Each entry is a list of file indices.
    packages: Vec<Vec<usize>>,
    /// (language family, folder) -> its place in `packages`.
    package_of_dir: HashMap<(Lang, &'a str), usize>,
    /// Method -> the type it belongs to, for methods written outside
    /// their type (Go methods, Rust `impl` blocks).
    owners: HashMap<DefRef, DefRef>,
    /// Type -> its methods that are written outside it, by name.
    owned: HashMap<DefRef, HashMap<&'a str, DefRef>>,
    /// Type -> the Rust traits implemented for it.
    trait_impls: HashMap<DefRef, Vec<DefRef>>,
}

/// The import rules of every language, loaded once per scan.
struct Resolvers {
    tsjs: TsJsResolver,
    python: PythonResolver,
    rust: RustResolver,
    go: GoResolver,
    c_cpp: CCppResolver,
    jvm: JvmResolver,
    csharp: CSharpResolver,
    ruby: RubyResolver,
    php: PhpResolver,
    swift: SwiftResolver,
}

impl Resolvers {
    fn load(root: &Path, paths: &[String], files: &[ProjectFile]) -> Resolvers {
        let mut csharp = CSharpResolver::load(root, paths);
        for file in files {
            if matches!(file.class, FileClass::Code(Lang::CSharp, _)) {
                if let Some(ns) = file.facts.as_ref().and_then(|f| f.package.as_deref()) {
                    csharp.register_namespace(ns, dir_of(&file.path));
                }
            }
        }
        Resolvers {
            tsjs: TsJsResolver::load(root, paths),
            python: PythonResolver::load(root, paths),
            rust: RustResolver::load(root, paths),
            go: GoResolver::load(root, paths),
            c_cpp: CCppResolver::load(root, paths),
            jvm: JvmResolver::load(root, paths),
            csharp,
            ruby: RubyResolver::load(root, paths),
            php: PhpResolver::load(root, paths),
            swift: SwiftResolver::load(root, paths),
        }
    }

    /// Where the import `source`, written in `importer`, leads to.
    fn resolve(&self, lang: Lang, source: &str, importer: &str, facts: &FileFacts) -> ImportTarget {
        match family(lang) {
            Lang::TypeScript => self.tsjs.resolve(source, importer),
            Lang::Python => {
                self.python
                    .resolve_with_roots(source, importer, &facts.python_sys_paths)
            }
            Lang::Rust => self.rust.resolve(source, importer),
            Lang::Go => self.go.resolve(source, importer),
            Lang::C => self.c_cpp.resolve(source, importer),
            Lang::Java => self.jvm.resolve(source, importer),
            Lang::CSharp => self.csharp.resolve(source, importer),
            Lang::Ruby => self.ruby.resolve(source, importer),
            Lang::Php => self.php.resolve(source, importer),
            Lang::Swift => self.swift.resolve(source, importer),
            Lang::Sql => ImportTarget::External,
            Lang::JavaScript
            | Lang::Notebook
            | Lang::Cpp
            | Lang::Kotlin
            | Lang::Vue
            | Lang::Svelte
            | Lang::Astro => unreachable!("mapped by family()"),
        }
    }

    /// The module file that `name` stands for, when an imported name can be
    /// a module of its own (see `Linker::submodules`).
    fn submodule(
        &self,
        lang: Lang,
        source: &str,
        name: &str,
        importer: &str,
        facts: &FileFacts,
    ) -> Option<String> {
        if name == "*" {
            return None;
        }
        match family(lang) {
            Lang::Python => match self.python.resolve_with_roots(
                &python::submodule_source(source, name),
                importer,
                &facts.python_sys_paths,
            ) {
                ImportTarget::File(path) => Some(path),
                _ => None,
            },
            Lang::Rust => self
                .rust
                .resolve_module(&format!("{source}::{name}"), importer),
            _ => None,
        }
    }
}

/// Build the graph for the whole project.
pub fn build_graph(root: &Path, files: &[ProjectFile]) -> Linked {
    let all_paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let resolvers = Resolvers::load(root, &all_paths, files);
    let mut linker = Linker::new(files, &resolvers);
    linker.link_owners();
    linker.build()
}

impl<'a> Linker<'a> {
    fn new(files: &'a [ProjectFile], resolvers: &'a Resolvers) -> Linker<'a> {
        let index_of: HashMap<&str, usize> = files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.as_str(), i))
            .collect();
        let mut submodules = Vec::with_capacity(files.len());

        // Folder/namespace packages for Go, JVM (Java/Kotlin), C#, Swift, and SQL.
        let mut packages: Vec<Vec<usize>> = Vec::new();
        let mut package_of_dir: HashMap<(Lang, &str), usize> = HashMap::new();
        for (file_index, file) in files.iter().enumerate() {
            if let FileClass::Code(lang, _) = file.class {
                if uses_folder_packages(lang) {
                    let key = package_key(lang, &file.path);
                    let package = *package_of_dir.entry(key).or_insert_with(|| {
                        packages.push(Vec::new());
                        packages.len() - 1
                    });
                    packages[package].push(file_index);
                }
            }
        }

        let mut def_ids = Vec::with_capacity(files.len());
        let mut import_targets = Vec::with_capacity(files.len());
        let mut scopes = Vec::with_capacity(files.len());
        let mut members = Vec::with_capacity(files.len());
        let mut bindings = Vec::with_capacity(files.len());
        let mut methods_by_name: HashMap<(Lang, &str), Vec<DefRef>> = HashMap::new();
        let mut function_names = HashSet::new();
        let mut method_names = HashSet::new();

        for (file_index, file) in files.iter().enumerate() {
            let mut scope: HashMap<(Option<usize>, &str), usize> = HashMap::new();
            let mut member: HashMap<(Option<usize>, &str), usize> = HashMap::new();
            let mut binding: HashMap<&str, (usize, usize)> = HashMap::new();
            let mut submodule: HashMap<(usize, usize), usize> = HashMap::new();
            let mut targets = Vec::new();

            if let (Some(facts), FileClass::Code(lang, _)) = (&file.facts, file.class) {
                for (def_index, def) in facts.defs.iter().enumerate() {
                    let key = (def.parent, def.name.as_str());
                    let named = (family(lang), def.name.as_str());
                    match def.kind {
                        DefKind::Method => method_names.insert(named),
                        DefKind::Function | DefKind::Class => function_names.insert(named),
                        _ => false,
                    };
                    if def.kind == DefKind::Method {
                        member.entry(key).or_insert(def_index);
                        methods_by_name
                            .entry(named)
                            .or_default()
                            .push((file_index, def_index));
                    } else {
                        scope.entry(key).or_insert(def_index);
                    }
                }
                for (import_index, import) in facts.imports.iter().enumerate() {
                    let target = resolvers.resolve(lang, &import.source, &file.path, facts);
                    // Rust's `pub use` also makes the name usable in this file.
                    let binds = matches!(import.kind, ImportKind::Import | ImportKind::Require)
                        || (lang == Lang::Rust && import.kind == ImportKind::ReExport);
                    if binds {
                        for (name_index, name) in import.names.iter().enumerate() {
                            // A Go import without a name of its own is used
                            // under the name its package gives itself.
                            let local: &str = if lang == Lang::Go && name.local.is_empty() {
                                let declared = match &target {
                                    ImportTarget::Folder(dir) => package_of_dir
                                        .get(&(Lang::Go, dir.as_str()))
                                        .and_then(|&package| {
                                            packages[package].iter().find_map(|&member| {
                                                let name = files[member]
                                                    .facts
                                                    .as_ref()?
                                                    .package
                                                    .as_deref()?;
                                                (!name.ends_with("_test")).then_some(name)
                                            })
                                        }),
                                    _ => None,
                                };
                                declared.unwrap_or_else(|| go::default_package_name(&import.source))
                            } else {
                                name.local.as_str()
                            };
                            binding.entry(local).or_insert((import_index, name_index));
                            let module = resolvers
                                .submodule(lang, &import.source, &name.name, &file.path, facts)
                                .and_then(|path| index_of.get(path.as_str()).copied());
                            if let Some(module) = module {
                                submodule.insert((import_index, name_index), module);
                            }
                        }
                    }
                    targets.push(target);
                }
            }

            def_ids.push(make_def_ids(file));
            import_targets.push(targets);
            scopes.push(scope);
            members.push(member);
            bindings.push(binding);
            submodules.push(submodule);
        }

        Linker {
            files,
            index_of,
            def_ids,
            import_targets,
            scopes,
            members,
            bindings,
            submodules,
            methods_by_name,
            function_names,
            method_names,
            resolvers,
            packages,
            package_of_dir,
            reach: Vec::new(),
            owners: HashMap::new(),
            owned: HashMap::new(),
            trait_impls: HashMap::new(),
        }
    }

    fn facts(&self, file: usize) -> Option<&'a FileFacts> {
        self.files[file].facts.as_ref()
    }

    fn lang(&self, file: usize) -> Option<Lang> {
        match self.files[file].class {
            FileClass::Code(lang, _) => Some(lang),
            _ => None,
        }
    }

    /// The files that `file` imports everything from: `from x import *`,
    /// `#include "foo.h"`, `require_relative "foo"`, `using MyApp.Services;`,
    /// `import com.example.shop.*;`.
    fn wildcard_targets(&self, file: usize) -> Vec<usize> {
        let imports = self
            .facts(file)
            .map(|facts| facts.imports.as_slice())
            .unwrap_or(&[]);
        let lang = self.lang(file);
        let fam = lang.map(family);
        let mut out = Vec::new();
        for (import_index, import) in imports.iter().enumerate() {
            let binds = matches!(import.kind, ImportKind::Import | ImportKind::Require)
                || (import.kind == ImportKind::ReExport && lang == Some(Lang::Rust));
            let is_wildcard = binds && import.names.iter().any(|n| n.name == "*" && n.local == "*");
            if !is_wildcard {
                continue;
            }
            match &self.import_targets[file][import_index] {
                ImportTarget::File(path) => {
                    if let Some(&idx) = self.index_of.get(path.as_str()) {
                        out.push(idx);
                    }
                }
                ImportTarget::Folder(dir) => {
                    if let Some(fam) = fam {
                        if let Some(&pkg) = self.package_of_dir.get(&(fam, dir.as_str())) {
                            out.extend(self.packages[pkg].iter().copied());
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The project file an import leads to, as a file index.
    fn target_file(&self, file: usize, import: usize) -> Option<usize> {
        match &self.import_targets[file][import] {
            ImportTarget::File(path) => self.index_of.get(path.as_str()).copied(),
            _ => None,
        }
    }

    /// Find the definition that `file` exports under `name`.
    /// Follows `export { x } from "./y"` chains up to `depth` steps.
    fn find_export(&self, file: usize, name: &str, depth: u8) -> Option<DefRef> {
        let facts = self.facts(file)?;
        if depth == 0 {
            return None;
        }

        // 1. A definition marked `export` (or `export default`).
        let direct = facts.defs.iter().position(|def| {
            def.parent.is_none()
                && if name == "default" {
                    def.default_export
                } else {
                    def.exported && !def.default_export && def.name == name
                }
        });
        if let Some(def) = direct {
            return Some((file, def));
        }

        // 2. `export { local as name }` or `export default local`.
        for export in facts.exports.iter().filter(|e| e.exported == name) {
            if let Some(&def) = self.scopes[file].get(&(None, export.local.as_str())) {
                return Some((file, def));
            }
            // The exported thing was itself imported from somewhere else.
            if let Some(&(import, name_index)) = self.bindings[file].get(export.local.as_str()) {
                let imported_name = &facts.imports[import].names[name_index].name;
                if let Some(target) = self.target_file(file, import) {
                    if let Some(found) = self.find_export(target, imported_name, depth - 1) {
                        return Some(found);
                    }
                }
            }
        }

        // 3. `export { x as name } from "./y"` and `export * from "./y"`.
        for (import_index, import) in facts.imports.iter().enumerate() {
            if import.kind != ImportKind::ReExport {
                continue;
            }
            let Some(target) = self.target_file(file, import_index) else {
                continue;
            };
            for imported in &import.names {
                let wanted = if imported.name == "*" && imported.local == "*" {
                    name // export * passes every name through unchanged
                } else if imported.local == name && imported.name != "*" {
                    imported.name.as_str()
                } else {
                    continue;
                };
                if let Some(found) = self.find_export(target, wanted, depth - 1) {
                    return Some(found);
                }
            }
        }

        // 4. Older `module.exports = { ... }` files have no `export` words.
        //    A top-level definition with the right name is the best match.
        if name != "default" {
            if let Some(&def) = self.scopes[file].get(&(None, name)) {
                return Some((file, def));
            }
        }

        // 5. In Python, a name that a file imports can be imported from
        //    that file in turn. Packages use this all the time:
        //    `shop/__init__.py` holds `from .cart import Cart`, and other
        //    files then write `from shop import Cart`.
        if self.lang(file).map(family) == Some(Lang::Python) {
            if let Some(&(import, name_index)) = self.bindings[file].get(name) {
                let imported_name = &facts.imports[import].names[name_index].name;
                if imported_name != "*" {
                    if let Some(target) = self.target_file(file, import) {
                        if let Some(found) = self.find_export(target, imported_name, depth - 1) {
                            return Some(found);
                        }
                    }
                }
            }
            for target in self.wildcard_targets(file) {
                if let Some(found) = self.find_export(target, name, depth - 1) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// What does `name` mean when written inside definition `scope` of `file`?
    fn lookup(&self, file: usize, name: &str, scope: Option<usize>) -> Lookup {
        let Some(facts) = self.facts(file) else {
            return Lookup::NotFound;
        };

        // Definitions in the surrounding scopes, innermost first.
        let mut current = scope;
        loop {
            if let Some(&def) = self.scopes[file].get(&(current, name)) {
                return Lookup::Def((file, def));
            }
            match current {
                Some(def) => current = facts.defs[def].parent,
                None => break,
            }
        }

        // Names brought in by an import.
        if let Some(&(import, name_index)) = self.bindings[file].get(name) {
            let imported_name = &facts.imports[import].names[name_index].name;
            // `from shop import cart`: a name that `shop` defines wins. If
            // there is none, `cart` is the module `shop/cart.py`.
            if let Some(&module) = self.submodules[file].get(&(import, name_index)) {
                let defined = self
                    .target_file(file, import)
                    .and_then(|target| self.find_export(target, imported_name, 5));
                return match defined {
                    Some(def) => Lookup::Def(def),
                    None => Lookup::Namespace(module),
                };
            }
            return match &self.import_targets[file][import] {
                ImportTarget::External => Lookup::External,
                ImportTarget::Missing => Lookup::ImportedValue,
                ImportTarget::Folder(dir) => match self
                    .lang(file)
                    .and_then(|lang| self.package_of_dir.get(&(family(lang), dir.as_str())))
                {
                    Some(&package) => Lookup::Package(package),
                    None => Lookup::ImportedValue,
                },
                ImportTarget::File(path) => {
                    let Some(&target) = self.index_of.get(path.as_str()) else {
                        return Lookup::ImportedValue;
                    };
                    if imported_name == "*" {
                        Lookup::Namespace(target)
                    } else {
                        match self.find_export(target, imported_name, 5) {
                            Some(def) => Lookup::Def(def),
                            None => Lookup::ImportedValue,
                        }
                    }
                }
            };
        }

        // In Go, JVM (Java/Kotlin), C#, Swift, and SQL, files of the same
        // package/folder (or project schema for SQL) share their top-level names.
        if let Some(lang) = self.lang(file).filter(|&l| uses_folder_packages(l)) {
            let key = package_key(lang, &self.files[file].path);
            let own_package = self.package_of_dir.get(&key);
            if let Some(def) = own_package.and_then(|&package| self.find_in_package(package, name))
            {
                return Lookup::Def(def);
            }
        }

        // `from x import *` brings in every name of `x`.
        for target in self.wildcard_targets(file) {
            if let Some(def) = self.find_export(target, name, 5) {
                return Lookup::Def(def);
            }
        }
        Lookup::NotFound
    }

    /// Find method `name` in a class or, failing that, in the classes it
    /// extends.
    fn method_in_class(&self, class: DefRef, name: &str, depth: u8) -> Option<DefRef> {
        let (file, class_index) = class;
        if let Some(&def) = self.members[file].get(&(Some(class_index), name)) {
            return Some((file, def));
        }
        if let Some(&def) = self.owned.get(&class).and_then(|methods| methods.get(name)) {
            return Some(def);
        }
        self.method_in_bases(class, name, depth)
    }

    fn method_in_bases(&self, class: DefRef, name: &str, depth: u8) -> Option<DefRef> {
        let (file, class_index) = class;
        if depth == 0 {
            return None;
        }
        let facts = self.facts(file)?;
        let bases = facts
            .refs
            .iter()
            .filter(|r| r.kind == RefKind::Extends && r.in_def == Some(class_index));
        for base in bases {
            if let Lookup::Def(base_class) =
                self.lookup(file, &base.name, facts.defs[class_index].parent)
            {
                if base_class != class {
                    if let Some(found) = self.method_in_class(base_class, name, depth - 1) {
                        return Some(found);
                    }
                }
            }
        }
        // Rust: a method that a trait gives to the type.
        for &implemented in self
            .trait_impls
            .get(&class)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if implemented != class {
                if let Some(found) = self.method_in_class(implemented, name, depth - 1) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Does the project define something this reference could mean?
    /// Used only for the "not linked" count.
    fn defines_name_for(&self, file: usize, r: &Ref) -> bool {
        let name = r.name.as_str();
        let Some(lang) = self.lang(file).map(family) else {
            return false;
        };
        match r.receiver {
            // `foo()` can only mean a function or a class.
            None => self.function_names.contains(&(lang, name)),
            // `x.map()` on an unknown object: `map` is a built-in name, so a
            // project method called `map` is not a likely target.
            Some(_) => self.method_names.contains(&(lang, name)) && !is_builtin_method(name),
        }
    }

    /// The type written in the code for variable `name`, as seen from inside
    /// definition `scope`. Looks in the innermost scope first.
    fn var_type(&self, file: usize, name: &str, scope: Option<usize>) -> Option<&'a str> {
        let facts = self.facts(file)?;
        let mut current = scope;
        loop {
            let found = facts
                .var_types
                .iter()
                .find(|v| !v.field && v.in_def == current && v.name == name);
            if let Some(found) = found {
                return Some(found.type_name.as_str());
            }
            current = facts.defs[current?].parent;
        }
    }

    /// The type of the field `this.name` of a class.
    fn field_type(&self, class: DefRef, name: &str) -> Option<&'a str> {
        let facts = self.facts(class.0)?;
        facts
            .var_types
            .iter()
            .find(|v| {
                v.field && v.name == name && self.enclosing_class(class.0, v.in_def) == Some(class)
            })
            .map(|v| v.type_name.as_str())
    }

    /// What a written type stands for. `type_name` is what extraction
    /// stored: `Cart`, `shop::Cart`, or `call:open` for "whatever `open()`
    /// returns".
    fn type_of(&self, file: usize, type_name: &str, scope: Option<usize>, depth: u8) -> TypeOf {
        if depth == 0 {
            return TypeOf::Unknown;
        }
        if let Some(called) = type_name.strip_prefix("call:") {
            let (receiver, name) = match called.rsplit_once("::") {
                Some((receiver, name)) => (Some(receiver), name),
                None => (None, called),
            };
            return match self.resolve_call(file, receiver, name, scope, RefKind::Call, depth - 1) {
                Outcome::Linked(def, Confidence::Exact) => {
                    let Some(found) = self.facts(def.0).map(|facts| &facts.defs[def.1]) else {
                        return TypeOf::Unknown;
                    };
                    if holds_methods(found.kind) {
                        // Calling a class makes an object of that class.
                        TypeOf::Def(def)
                    } else {
                        match found.returns.as_deref() {
                            Some(returns) => self.type_of(def.0, returns, found.parent, depth - 1),
                            None => TypeOf::Unknown,
                        }
                    }
                }
                Outcome::Library => TypeOf::External,
                // Rust: `Cart::default()` makes a `Cart`, also when
                // `#[derive(Default)]` wrote the function for us.
                _ if name == "default" => match receiver {
                    Some(receiver) => self.type_of(file, receiver, scope, depth - 1),
                    None => TypeOf::Unknown,
                },
                _ => TypeOf::Unknown,
            };
        }

        let found = match type_name.rsplit_once("::") {
            Some((path, name)) => match self.resolve_scope_path(file, path, scope) {
                Some(PathEnd::Module(module)) => self.find_export(module, name, 5),
                Some(PathEnd::Package(package)) => self.find_in_package(package, name),
                Some(PathEnd::External) => return TypeOf::External,
                Some(PathEnd::Type(_)) | None => None,
            },
            None => match self.lookup(file, type_name, scope) {
                Lookup::Def(def) => Some(def),
                Lookup::External => return TypeOf::External,
                Lookup::NotFound if self.is_builtin_type(file, type_name) => {
                    return TypeOf::External
                }
                _ => None,
            },
        };
        match found {
            Some(def)
                if self
                    .facts(def.0)
                    .is_some_and(|facts| holds_methods(facts.defs[def.1].kind)) =>
            {
                TypeOf::Def(def)
            }
            _ => TypeOf::Unknown,
        }
    }

    /// The project's definition that a written type stands for.
    fn resolve_type(
        &self,
        file: usize,
        type_name: &str,
        scope: Option<usize>,
        depth: u8,
    ) -> Option<DefRef> {
        match self.type_of(file, type_name, scope, depth) {
            TypeOf::Def(def) => Some(def),
            _ => None,
        }
    }

    /// `object.name()` where the code states the type of `object`. `None`
    /// means the type told us nothing.
    fn call_on_type(
        &self,
        file: usize,
        type_name: &str,
        scope: Option<usize>,
        name: &str,
        depth: u8,
    ) -> Option<Outcome> {
        match self.type_of(file, type_name, scope, depth) {
            TypeOf::Def(type_def) => {
                if let Some(def) = self.method_in_class(type_def, name, 5) {
                    return Some(Outcome::Linked(def, Confidence::Exact));
                }
                // A class we know that has no such method: the method
                // comes from a library the class builds on. An interface
                // only describes an object, so there we keep looking.
                let kind = self.facts(type_def.0)?.defs[type_def.1].kind;
                matches!(kind, DefKind::Class | DefKind::Enum).then_some(Outcome::Library)
            }
            TypeOf::External => Some(Outcome::Library),
            TypeOf::Unknown => None,
        }
    }

    /// Is `name` a type that the language itself provides?
    fn is_builtin_type(&self, file: usize, name: &str) -> bool {
        match self.lang(file).map(family) {
            Some(Lang::Python) => PYTHON_BUILTINS.contains(&name),
            Some(Lang::Go) => GO_BUILTINS.contains(&name),
            Some(Lang::Rust) => RUST_BUILTIN_TYPES.contains(&name),
            Some(Lang::TypeScript) => JS_BUILTIN_TYPES.contains(&name),
            _ => false,
        }
    }

    /// Where a path written before a name ends: `utils` in `utils.name()`,
    /// `crate::store` in `crate::store::open()`.
    fn resolve_scope_path(&self, file: usize, path: &str, scope: Option<usize>) -> Option<PathEnd> {
        let mut parts = path.split("::");
        let first = parts.next()?;
        let rest: Vec<&str> = parts.collect();

        let mut module = match self.lookup(file, first, scope) {
            Lookup::Namespace(module) => module,
            Lookup::Package(package) => {
                return rest.is_empty().then_some(PathEnd::Package(package))
            }
            Lookup::Def(def) => return rest.is_empty().then_some(PathEnd::Type(def)),
            Lookup::External => return Some(PathEnd::External),
            Lookup::ImportedValue => return None,
            Lookup::NotFound => {
                // A Rust path that was not imported: `crate::store`,
                // `std::fs`, or the name of another crate.
                if rest.is_empty() || self.lang(file) != Some(Lang::Rust) {
                    return None;
                }
                match self.resolvers.rust.start(first, &self.files[file].path) {
                    Start::Module(start_file) => *self.index_of.get(start_file.as_str())?,
                    Start::External => return Some(PathEnd::External),
                    Start::Missing => return None,
                }
            }
        };

        for (index, part) in rest.iter().enumerate() {
            let child = self
                .resolvers
                .rust
                .child_module(&self.files[module].path, part)
                .and_then(|child| self.index_of.get(child.as_str()).copied());
            match child {
                Some(child) => module = child,
                // Not a module. As the last part it can be a type that
                // the module holds: `store::Store` in `store::Store::open()`.
                None if index + 1 == rest.len() => {
                    return self.find_export(module, part, 5).map(PathEnd::Type);
                }
                None => return None,
            }
        }
        Some(PathEnd::Module(module))
    }

    /// A top-level definition called `name` in any file of a Go package.
    fn find_in_package(&self, package: usize, name: &str) -> Option<DefRef> {
        self.packages[package]
            .iter()
            .find_map(|&file| self.scopes[file].get(&(None, name)).map(|&def| (file, def)))
    }

    /// The class (or struct, enum, trait) that a definition belongs to.
    fn enclosing_class(&self, file: usize, scope: Option<usize>) -> Option<DefRef> {
        let facts = self.facts(file)?;
        let mut current = scope;
        while let Some(def) = current {
            if matches!(
                facts.defs[def].kind,
                DefKind::Class | DefKind::Interface | DefKind::Enum
            ) {
                return Some((file, def));
            }
            if let Some(&owner) = self.owners.get(&(file, def)) {
                return Some(owner);
            }
            current = facts.defs[def].parent;
        }
        None
    }

    /// Is `name` a function that the language itself provides?
    fn is_language_builtin(&self, file: usize, name: &str) -> bool {
        match self.lang(file).map(family) {
            Some(Lang::Python) => PYTHON_BUILTINS.contains(&name),
            Some(Lang::Go) => GO_BUILTINS.contains(&name),
            _ => false,
        }
    }

    /// Works out which type each method written outside its type belongs
    /// to, and which traits are implemented for which type.
    fn link_owners(&mut self) {
        let files = self.files;
        let mut owners = HashMap::new();
        let mut owned: HashMap<DefRef, HashMap<&'a str, DefRef>> = HashMap::new();
        for (file, project_file) in files.iter().enumerate() {
            let Some(facts) = &project_file.facts else {
                continue;
            };
            for (index, def) in facts.defs.iter().enumerate() {
                let Some(owner) = def.owner.as_deref() else {
                    continue;
                };
                let Some(type_def) = self.resolve_type(file, owner, None, 3) else {
                    continue;
                };
                owners.insert((file, index), type_def);
                owned
                    .entry(type_def)
                    .or_default()
                    .entry(def.name.as_str())
                    .or_insert((file, index));
            }
        }
        self.owners = owners;
        self.owned = owned;

        let mut trait_impls: HashMap<DefRef, Vec<DefRef>> = HashMap::new();
        for (file, project_file) in files.iter().enumerate() {
            let Some(facts) = &project_file.facts else {
                continue;
            };
            for r in facts.refs.iter().filter(|r| r.kind == RefKind::Implements) {
                let Some(owner) = r.owner.as_deref() else {
                    continue;
                };
                let Some(type_def) = self.resolve_type(file, owner, None, 3) else {
                    continue;
                };
                if let Outcome::Linked(trait_def, _) = self.resolve_ref(file, r) {
                    trait_impls.entry(type_def).or_default().push(trait_def);
                }
            }
        }
        self.trait_impls = trait_impls;

        // Which files each file can see.
        let mut reach = Vec::with_capacity(files.len());
        for (file, project_file) in files.iter().enumerate() {
            let mut near: HashSet<usize> = HashSet::new();
            let imports = project_file
                .facts
                .as_ref()
                .map(|facts| facts.imports.as_slice())
                .unwrap_or(&[]);
            for (import_index, import) in imports.iter().enumerate() {
                let target = self.target_file(file, import_index);
                near.extend(target);
                if let ImportTarget::Folder(dir) = &self.import_targets[file][import_index] {
                    if let Some(lang) = self.lang(file) {
                        if let Some(&package) =
                            self.package_of_dir.get(&(family(lang), dir.as_str()))
                        {
                            near.extend(self.packages[package].iter().copied());
                        }
                    }
                }
                for (name_index, name) in import.names.iter().enumerate() {
                    near.extend(
                        self.submodules[file]
                            .get(&(import_index, name_index))
                            .copied(),
                    );
                    // The file an imported name is really defined in. The
                    // file we import from may only pass the name on.
                    if name.name != "*" {
                        let defined =
                            target.and_then(|target| self.find_export(target, &name.name, 5));
                        near.extend(defined.map(|(def_file, _)| def_file));
                    }
                }
            }
            if let Some(lang) = self.lang(file).filter(|&l| uses_folder_packages(l)) {
                let key = package_key(lang, &project_file.path);
                if let Some(&package) = self.package_of_dir.get(&key) {
                    near.extend(self.packages[package].iter().copied());
                }
            }
            reach.push(near);
        }
        self.reach = reach;
    }

    /// Last resort for `something.name()` when we do not know what
    /// `something` is. We link only if exactly one method with that name
    /// is in sight: written in this file, or in a file this one imports
    /// from. A method somewhere else in the project that only happens to
    /// share the name is not enough.
    fn unique_method(&self, file: usize, name: &str) -> Outcome {
        // `__init__`, `__enter__` and friends exist on every Python object,
        // so the name alone says nothing about which one is meant.
        if is_builtin_method(name) || name.starts_with("__") {
            return Outcome::Outside;
        }
        let Some(lang) = self.lang(file).map(family) else {
            return Outcome::Outside;
        };
        let Some(candidates) = self.methods_by_name.get(&(lang, name)) else {
            return Outcome::Outside;
        };
        let mut in_sight = candidates
            .iter()
            .filter(|(def_file, _)| *def_file == file || self.reach[file].contains(def_file));
        match (in_sight.next(), in_sight.next()) {
            (Some(&only), None) => Outcome::Linked(only, Confidence::Inferred),
            (Some(_), Some(_)) => Outcome::Ambiguous,
            (None, _) => Outcome::Outside,
        }
    }

    fn resolve_ref(&self, file: usize, r: &Ref) -> Outcome {
        self.resolve_call(file, r.receiver.as_deref(), &r.name, r.in_def, r.kind, 4)
    }

    /// What `name()` or `receiver.name()` means when written inside
    /// definition `in_def` of `file`.
    fn resolve_call(
        &self,
        file: usize,
        receiver: Option<&str>,
        name: &str,
        in_def: Option<usize>,
        kind: RefKind,
        depth: u8,
    ) -> Outcome {
        let Some(receiver) = receiver else {
            // A plain name: `foo()`, `new Foo()`, `<Foo />`, `extends Foo`.
            // A plain name is always a local definition, an import, or
            // something the language provides. So if we cannot find it,
            // it is not project code and we do not guess.
            let scope = match kind {
                // `class A extends B`: look for B outside of A.
                RefKind::Extends | RefKind::Implements => {
                    in_def.and_then(|def| self.facts(file).and_then(|f| f.defs[def].parent))
                }
                _ => in_def,
            };
            return match self.lookup(file, name, scope) {
                Lookup::Def(def) => Outcome::Linked(def, Confidence::Exact),
                Lookup::External => Outcome::Library,
                Lookup::NotFound if self.is_language_builtin(file, name) => Outcome::Library,
                _ => Outcome::Outside,
            };
        };

        // A member call: `receiver.name()`.
        match receiver {
            "this" | "super" => {
                if let Some(class) = self.enclosing_class(file, in_def) {
                    let found = if receiver == "this" {
                        self.method_in_class(class, name, 5)
                    } else {
                        self.method_in_bases(class, name, 5)
                    };
                    if let Some(def) = found {
                        return Outcome::Linked(def, Confidence::Exact);
                    }
                    // `super.name()` that no class of the project provides
                    // is a method of a library class this one extends.
                    if receiver == "super" {
                        return Outcome::Library;
                    }
                }
                self.unique_method(file, name)
            }
            // `a.b.name()` or `f().name()`: we do not know the object.
            "" => self.unique_method(file, name),
            // `this.field.name()`: use the field's written type.
            field if field.starts_with("this.") => {
                let field = &field["this.".len()..];
                let found = self.enclosing_class(file, in_def).and_then(|class| {
                    let type_name = self.field_type(class, field)?;
                    self.call_on_type(class.0, type_name, None, name, depth)
                });
                found.unwrap_or_else(|| self.unique_method(file, name))
            }
            // `new Cart().name()`, Python's `Cart().name()`, or Go's
            // `NewCart().name()`.
            made if made.starts_with("new:") => {
                let type_name = &made["new:".len()..];
                self.call_on_type(file, type_name, in_def, name, depth)
                    .or_else(|| {
                        self.call_on_type(file, &format!("call:{type_name}"), in_def, name, depth)
                    })
                    .unwrap_or_else(|| self.unique_method(file, name))
            }
            object => {
                // `cart.name()` where the code says `cart` is a `Cart`.
                if let Some(type_name) = self.var_type(file, object, in_def) {
                    if let Some(outcome) = self.call_on_type(file, type_name, in_def, name, depth) {
                        return outcome;
                    }
                }
                self.resolve_named_receiver(file, object, name, in_def)
            }
        }
    }

    /// `object.name()` where `object` is a name with no written type, or a
    /// path such as `crate::store`.
    fn resolve_named_receiver(
        &self,
        file: usize,
        object: &str,
        name: &str,
        scope: Option<usize>,
    ) -> Outcome {
        let found = match self.resolve_scope_path(file, object, scope) {
            // utils.name() where utils is `import * as utils`.
            Some(PathEnd::Module(module)) => self.find_export(module, name, 5),
            // store.Open() where store is a Go package.
            Some(PathEnd::Package(package)) => self.find_in_package(package, name),
            // Cart.name() where Cart is a class we know.
            Some(PathEnd::Type(def)) => {
                let kind = self.facts(def.0).map(|f| f.defs[def.1].kind);
                kind.is_some_and(holds_methods)
                    .then(|| self.method_in_class(def, name, 5))
                    .flatten()
            }
            Some(PathEnd::External) => return Outcome::Library,
            // A variable, a parameter, or an imported object.
            None if !object.contains("::") => return self.unique_method(file, name),
            None => None,
        };
        match found {
            Some(def) => Outcome::Linked(def, Confidence::Exact),
            None => Outcome::Outside,
        }
    }

    fn build(&self) -> Linked {
        let mut unlinked: Vec<UnlinkedRef> = Vec::new();
        let mut nodes: Vec<Node> = Vec::new();
        let mut edges = EdgeSet::default();
        let mut stats = ResolveStats::new();

        // ---- folder nodes ----
        let mut folders: BTreeMap<String, ()> = BTreeMap::new();
        for file in self.files {
            let mut dir = dir_of(&file.path);
            loop {
                folders.insert(dir.to_string(), ());
                if dir.is_empty() {
                    break;
                }
                dir = dir_of(dir);
            }
        }
        for dir in folders.keys() {
            let id = folder_id(dir);
            let parent = (!dir.is_empty()).then(|| folder_id(dir_of(dir)));
            if let Some(parent) = &parent {
                edges.add(parent, &id, EdgeKind::Contains, Confidence::Exact, None);
            }
            nodes.push(Node {
                id,
                kind: NodeKind::Module,
                subkind: None,
                name: if dir.is_empty() {
                    ".".to_string()
                } else {
                    last_part(dir).to_string()
                },
                path: None,
                start_line: None,
                end_line: None,
                parent,
                exported: false,
                signature: None,
                doc: None,
                summary: None,
                loc: None,
                body_hash: None,
            });
        }

        // ---- file nodes and definition nodes ----
        for (file_index, file) in self.files.iter().enumerate() {
            let (kind, language) = match file.class {
                FileClass::Code(lang, _) => (NodeKind::File, Some(lang.as_str())),
                FileClass::OtherCode(language) => (NodeKind::File, Some(language)),
                FileClass::Dataset => (NodeKind::File, Some("dataset")),
                FileClass::Document => (NodeKind::Document, None),
                FileClass::Config => (NodeKind::Config, None),
            };
            let parent = folder_id(dir_of(&file.path));
            edges.add(
                &parent,
                &file.path,
                EdgeKind::Contains,
                Confidence::Exact,
                None,
            );
            nodes.push(Node {
                id: file.path.clone(),
                kind,
                subkind: language.map(str::to_string),
                name: last_part(&file.path).to_string(),
                path: Some(file.path.clone()),
                start_line: None,
                end_line: None,
                parent: Some(parent),
                exported: false,
                signature: None,
                doc: file.facts.as_ref().and_then(|facts| facts.doc.clone()),
                summary: None,
                loc: file.facts.as_ref().and_then(|facts| facts.loc).or(file.loc),
                body_hash: None,
            });

            let Some(facts) = &file.facts else { continue };
            let language_stats = stats
                .entry(language.unwrap_or("other").to_string())
                .or_default();
            language_stats.files += 1;
            language_stats.symbols += facts.defs.len();

            for (def_index, def) in facts.defs.iter().enumerate() {
                let id = &self.def_ids[file_index][def_index];
                let parent = match (def.parent, self.owners.get(&(file_index, def_index))) {
                    (Some(parent), _) => self.def_ids[file_index][parent].clone(),
                    // A method written outside its type is shown inside it
                    // when both are in the same file.
                    (None, Some(&(owner_file, owner))) if owner_file == file_index => {
                        self.def_ids[file_index][owner].clone()
                    }
                    _ => file.path.clone(),
                };
                edges.add(
                    &parent,
                    id,
                    EdgeKind::Contains,
                    Confidence::Exact,
                    Some(def.start_line),
                );
                let (kind, subkind): (NodeKind, Option<String>) = match def.kind {
                    DefKind::Function => (NodeKind::Function, None),
                    DefKind::Method => (NodeKind::Function, Some("method".to_string())),
                    DefKind::Class => (NodeKind::Class, None),
                    DefKind::NotebookSection => (
                        NodeKind::Function,
                        Some(Node::notebook_section_subkind(def.stage)),
                    ),
                    other => (NodeKind::Class, Some(other.as_str().to_string())),
                };
                nodes.push(Node {
                    id: id.clone(),
                    kind,
                    subkind,
                    name: def.name.clone(),
                    path: Some(file.path.clone()),
                    start_line: Some(def.start_line),
                    end_line: Some(def.end_line),
                    parent: Some(parent),
                    exported: def.exported,
                    signature: Some(def.signature.clone()),
                    doc: def.doc.clone(),
                    summary: None,
                    loc: Some(def.end_line.saturating_sub(def.start_line) + 1),
                    // Filled in by the scan, which has the source text.
                    body_hash: None,
                });
            }
        }

        // What every reference means, worked out once.
        let outcomes: Vec<Vec<Outcome>> = self
            .files
            .iter()
            .enumerate()
            .map(|(file_index, file)| match &file.facts {
                Some(facts) => facts
                    .refs
                    .iter()
                    .map(|r| self.resolve_ref(file_index, r))
                    .collect(),
                None => Vec::new(),
            })
            .collect();

        // ---- import edges ----
        for (file_index, file) in self.files.iter().enumerate() {
            let Some(facts) = &file.facts else { continue };
            let language_stats = stats.entry(language_of(file).to_string()).or_default();
            let lang = self.lang(file_index);
            for (import_index, import) in facts.imports.iter().enumerate() {
                // The files this import leads to. First, imported names
                // that are modules themselves.
                let mut targets: Vec<&str> = Vec::new();
                for name_index in 0..import.names.len() {
                    if let Some(&module) =
                        self.submodules[file_index].get(&(import_index, name_index))
                    {
                        targets.push(&self.files[module].path);
                    }
                }
                let target = &self.import_targets[file_index][import_index];
                match target {
                    // Rust's `use crate::store;` is about `store.rs`, not
                    // about the file the crate starts in.
                    ImportTarget::File(_) if lang == Some(Lang::Rust) && !targets.is_empty() => {}
                    ImportTarget::File(path) => targets.insert(0, path),
                    // A folder package (Go, JVM wildcard, C# namespace, Swift target):
                    // link to the files of it that this file uses. If we saw no use,
                    // link to all non-test files of it.
                    ImportTarget::Folder(dir) => {
                        if let Some(&package) =
                            lang.and_then(|l| self.package_of_dir.get(&(family(l), dir.as_str())))
                        {
                            let members = &self.packages[package];
                            let mut used: Vec<usize> = outcomes[file_index]
                                .iter()
                                .filter_map(|outcome| match outcome {
                                    Outcome::Linked((target_file, _), _)
                                        if members.contains(target_file) =>
                                    {
                                        Some(*target_file)
                                    }
                                    _ => None,
                                })
                                .collect();
                            used.sort_unstable();
                            used.dedup();
                            if used.is_empty() {
                                used = members
                                    .iter()
                                    .copied()
                                    .filter(|&member| !is_test_path(&self.files[member].path))
                                    .collect();
                            }
                            targets.extend(
                                used.into_iter()
                                    .map(|member| self.files[member].path.as_str()),
                            );
                        }
                    }
                    ImportTarget::Missing | ImportTarget::External => {}
                }

                match target {
                    _ if !targets.is_empty() => language_stats.imports_resolved += 1,
                    ImportTarget::External => language_stats.imports_external += 1,
                    _ => language_stats.imports_missing += 1,
                }
                for target in targets {
                    if target == file.path {
                        continue;
                    }
                    edges.add(
                        &file.path,
                        target,
                        EdgeKind::Imports,
                        Confidence::Exact,
                        Some(import.line),
                    );
                    // A test file importing a file is taken to test it.
                    if is_test_path(&file.path) && !is_test_path(target) {
                        edges.add(
                            target,
                            &file.path,
                            EdgeKind::TestedBy,
                            Confidence::Inferred,
                            None,
                        );
                    }
                }
            }

            // Go keeps the tests of `store.go` in `store_test.go`, in the
            // same package, so no import connects the two.
            if let Some(tested) = file.path.strip_suffix("_test.go") {
                let tested = format!("{tested}.go");
                if self.index_of.contains_key(tested.as_str()) {
                    edges.add(
                        &tested,
                        &file.path,
                        EdgeKind::TestedBy,
                        Confidence::Inferred,
                        None,
                    );
                }
            }
        }

        // ---- call, inherit and implement edges ----
        for (file_index, file) in self.files.iter().enumerate() {
            let Some(facts) = &file.facts else { continue };
            let language_stats = stats.entry(language_of(file).to_string()).or_default();
            for (ref_index, r) in facts.refs.iter().enumerate() {
                let outcome = outcomes[file_index][ref_index];
                if let Outcome::Library = outcome {
                    language_stats.refs_outside += 1;
                    continue;
                }
                if let Outcome::Outside | Outcome::Ambiguous = outcome {
                    let ambiguous = matches!(outcome, Outcome::Ambiguous);
                    if ambiguous {
                        language_stats.refs_ambiguous += 1;
                    }
                    if ambiguous || self.defines_name_for(file_index, r) {
                        language_stats.refs_unlinked += 1;
                        unlinked.push(UnlinkedRef {
                            path: file.path.clone(),
                            line: r.line,
                            text: match r.receiver.as_deref() {
                                None => r.name.clone(),
                                Some("") => format!("(...).{}", r.name),
                                Some(made) if made.starts_with("new:") => {
                                    format!("{}().{}", &made["new:".len()..], r.name)
                                }
                                Some(receiver) => format!("{receiver}.{}", r.name),
                            },
                            ambiguous,
                        });
                    } else {
                        language_stats.refs_outside += 1;
                    }
                    continue;
                }
                match outcome {
                    Outcome::Outside | Outcome::Ambiguous | Outcome::Library => {}
                    Outcome::Linked((target_file, target_def), confidence) => {
                        match confidence {
                            Confidence::Exact => language_stats.refs_exact += 1,
                            Confidence::Inferred => language_stats.refs_inferred += 1,
                        }
                        let src = match (r.owner.as_deref(), r.in_def) {
                            // Rust's `impl Save for Store` is about `Store`.
                            (Some(owner), _) => match self.resolve_type(file_index, owner, None, 3)
                            {
                                Some((owner_file, owner)) => &self.def_ids[owner_file][owner],
                                None => continue,
                            },
                            (None, Some(def)) => &self.def_ids[file_index][def],
                            (None, None) => &file.path,
                        };
                        let dst = &self.def_ids[target_file][target_def];
                        if src == dst {
                            continue; // a function calling itself
                        }
                        let kind = match r.kind {
                            RefKind::Call | RefKind::New => EdgeKind::Calls,
                            RefKind::Jsx => EdgeKind::Renders,
                            RefKind::Extends => EdgeKind::Inherits,
                            RefKind::Implements => EdgeKind::Implements,
                        };
                        edges.add(src, dst, kind, confidence, Some(r.line));
                    }
                }
            }
        }

        // ---- data kept in memory, and the functions that read or change it ----
        self.link_data(&mut nodes, &mut edges);

        // ---- dataset files read or written by code / notebooks ----
        self.link_data_files(&mut edges);

        // ---- requests: a web app's request -> the server code that answers it ----
        http::link_requests(self.files, &self.def_ids, &mut |from, to, line| {
            edges.add(
                from,
                to,
                EdgeKind::Requests,
                Confidence::Inferred,
                Some(line),
            );
        });

        Linked {
            graph: Graph {
                nodes,
                edges: edges.into_vec(),
                ..Graph::default()
            },
            stats,
            unlinked,
        }
    }
}

/// A piece of data, addressed as (index of its file, index in its
/// `FileFacts::data`).
type DataRef = (usize, usize);

impl Linker<'_> {
    /// Data nodes, and `reads` and `writes` edges from the functions that
    /// name them. A use is linked only when its name leads to exactly this
    /// data: through the file's own top level, an import, the files of the
    /// same Go package, or `module.NAME` and `Class.NAME`. Nothing is
    /// guessed from a name alone.
    fn link_data(&self, nodes: &mut Vec<Node>, edges: &mut EdgeSet) {
        // Graph id of each piece of data; `None` when a function or class
        // already has that id.
        let mut data_ids: Vec<Vec<Option<String>>> = Vec::with_capacity(self.files.len());
        for (file_index, file) in self.files.iter().enumerate() {
            let Some(facts) = &file.facts else {
                data_ids.push(Vec::new());
                continue;
            };
            let taken: HashSet<&str> = self.def_ids[file_index]
                .iter()
                .map(String::as_str)
                .collect();
            let mut ids = Vec::with_capacity(facts.data.len());
            for data in &facts.data {
                let (id, parent) = match data.parent {
                    Some(class) => {
                        let class_id = &self.def_ids[file_index][class];
                        (format!("{class_id}.{}", data.name), class_id.clone())
                    }
                    None => (format!("{}#{}", file.path, data.name), file.path.clone()),
                };
                if taken.contains(id.as_str()) {
                    ids.push(None);
                    continue;
                }
                edges.add(
                    &parent,
                    &id,
                    EdgeKind::Contains,
                    Confidence::Exact,
                    Some(data.start_line),
                );
                nodes.push(Node {
                    id: id.clone(),
                    kind: NodeKind::Data,
                    subkind: None,
                    name: data.name.clone(),
                    path: Some(file.path.clone()),
                    start_line: Some(data.start_line),
                    end_line: Some(data.end_line),
                    parent: Some(parent),
                    exported: data.exported,
                    signature: Some(data.signature.clone()),
                    doc: data.doc.clone(),
                    summary: None,
                    loc: Some(data.end_line.saturating_sub(data.start_line) + 1),
                    body_hash: None,
                });
                ids.push(Some(id));
            }
            data_ids.push(ids);
        }

        for (file_index, file) in self.files.iter().enumerate() {
            let Some(facts) = &file.facts else { continue };
            for data_use in &facts.data_uses {
                let Some(def) = data_use.in_def else { continue };
                let Some((data_file, data)) = self.resolve_data(file_index, data_use) else {
                    continue;
                };
                let Some(dst) = &data_ids[data_file][data] else {
                    continue;
                };
                let shape = self.files[data_file]
                    .facts
                    .as_ref()
                    .map(|facts| facts.data[data].shape);
                let kind = match (data_use.access, shape) {
                    (DataAccess::Write, _) | (DataAccess::Change, Some(DataShape::Collection)) => {
                        EdgeKind::Writes
                    }
                    _ => EdgeKind::Reads,
                };
                edges.add(
                    &self.def_ids[file_index][def],
                    dst,
                    kind,
                    Confidence::Exact,
                    Some(data_use.line),
                );
            }
        }
    }

    /// The data a use names, if its name leads to exactly one.
    fn resolve_data(&self, file: usize, data_use: &DataUse) -> Option<DataRef> {
        let name = data_use.name.as_str();
        let Some(qualifier) = &data_use.qualifier else {
            if let Some(data) = self.data_in(file, name, None) {
                return Some((file, data));
            }
            let facts = self.facts(file)?;
            if let Some(&(import, name_index)) = self.bindings[file].get(name) {
                let imported = &facts.imports[import].names[name_index].name;
                if imported == "*" {
                    return None;
                }
                let target = self.target_file(file, import)?;
                return self.data_export(target, imported, 5);
            }
            // Go: the files of one folder that say the same `package`
            // share their top-level names.
            if self.lang(file) == Some(Lang::Go) {
                let package = *self
                    .package_of_dir
                    .get(&(Lang::Go, dir_of(&self.files[file].path)))?;
                return self.packages[package].iter().find_map(|&member| {
                    let same_package = self.facts(member)?.package == facts.package;
                    let data = self.data_in(member, name, None).filter(|_| same_package)?;
                    Some((member, data))
                });
            }
            return None;
        };
        match self.lookup(file, qualifier, data_use.in_def) {
            Lookup::Namespace(target) => self.data_export(target, name, 5),
            Lookup::Package(package) => self.packages[package]
                .iter()
                .find_map(|&member| Some((member, self.data_in(member, name, None)?))),
            Lookup::Def((class_file, class)) => {
                let is_class = self.facts(class_file)?.defs[class].kind == DefKind::Class;
                let data = self
                    .data_in(class_file, name, Some(class))
                    .filter(|_| is_class)?;
                Some((class_file, data))
            }
            _ => None,
        }
    }

    /// Data called `name` at the top level of `file` (`class: None`) or in
    /// one of its classes.
    fn data_in(&self, file: usize, name: &str, class: Option<usize>) -> Option<usize> {
        self.facts(file)?
            .data
            .iter()
            .position(|data| data.parent == class && data.name == name)
    }

    /// The data `file` offers under `name`: its own, or one it imports and
    /// passes on (`export { X } from "./y"`, Rust's `pub use`, and the
    /// names a Python package's `__init__.py` imports).
    fn data_export(&self, file: usize, name: &str, depth: u8) -> Option<DataRef> {
        if depth == 0 {
            return None;
        }
        if let Some(data) = self.data_in(file, name, None) {
            return Some((file, data));
        }
        let facts = self.facts(file)?;
        // `export { local as name }`
        for export in facts.exports.iter().filter(|e| e.exported == name) {
            if let Some(data) = self.data_in(file, &export.local, None) {
                return Some((file, data));
            }
        }
        let python = self.lang(file).map(family) == Some(Lang::Python);
        for (import_index, import) in facts.imports.iter().enumerate() {
            let passes_on = import.kind == ImportKind::ReExport
                || (python && import.kind == ImportKind::Import);
            if !passes_on {
                continue;
            }
            for imported in &import.names {
                if imported.local != name || imported.name == "*" {
                    continue;
                }
                if let Some(target) = self.target_file(file, import_index) {
                    if let Some(found) = self.data_export(target, &imported.name, depth - 1) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    /// Links `FileFacts::data_files` (`read_csv`, `to_csv`, `read_parquet`, ...)
    /// to matching dataset/file nodes in the project as `EdgeKind::Reads` or
    /// `EdgeKind::Writes` edges.
    fn link_data_files(&self, edges: &mut EdgeSet) {
        if !self
            .files
            .iter()
            .any(|f| f.facts.as_ref().is_some_and(|fa| !fa.data_files.is_empty()))
        {
            return;
        }
        let mut by_basename: HashMap<&str, Vec<&str>> = HashMap::new();
        for file in self.files {
            let base = last_part(&file.path);
            by_basename
                .entry(base)
                .or_default()
                .push(file.path.as_str());
        }

        for (file_index, file) in self.files.iter().enumerate() {
            let Some(facts) = &file.facts else { continue };
            if facts.data_files.is_empty() {
                continue;
            }
            let importer_dir = dir_of(&file.path);
            for dref in &facts.data_files {
                let resolved: Option<(&str, Confidence)> = self
                    .index_of
                    .get_key_value(dref.path.as_str())
                    .map(|(&path, _)| (path, Confidence::Exact))
                    .or_else(|| {
                        let rel = tsjs::join_normalized(importer_dir, &dref.path)?;
                        self.index_of
                            .get_key_value(rel.as_str())
                            .map(|(&path, _)| (path, Confidence::Exact))
                    })
                    .or_else(|| {
                        let norm = tsjs::join_normalized("", &dref.path)?;
                        self.index_of
                            .get_key_value(norm.as_str())
                            .map(|(&path, _)| (path, Confidence::Exact))
                    })
                    .or_else(|| {
                        let base = last_part(&dref.path);
                        match by_basename.get(base).map(Vec::as_slice) {
                            Some([only]) => Some((*only, Confidence::Inferred)),
                            _ => None,
                        }
                    });
                let Some((dst, confidence)) = resolved else {
                    continue;
                };
                let src = dref
                    .in_def
                    .and_then(|def_idx| self.def_ids[file_index].get(def_idx))
                    .unwrap_or(&file.path);
                let edge_kind = match dref.access {
                    DataAccess::Write => EdgeKind::Writes,
                    DataAccess::Read | DataAccess::Change => EdgeKind::Reads,
                };
                edges.add(src, dst, edge_kind, confidence, Some(dref.line));
            }
        }
    }
}

/// Collects edges and keeps one per (from, to, kind): the most certain one,
/// at its first line.
#[derive(Default)]
struct EdgeSet {
    edges: BTreeMap<(String, String, EdgeKind), (Confidence, Option<u32>)>,
}

impl EdgeSet {
    fn add(
        &mut self,
        src: &str,
        dst: &str,
        kind: EdgeKind,
        confidence: Confidence,
        line: Option<u32>,
    ) {
        let key = (src.to_string(), dst.to_string(), kind);
        let entry = self.edges.entry(key).or_insert((confidence, line));
        entry.0 = entry.0.min(confidence); // Exact sorts before Inferred
        entry.1 = match (entry.1, line) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }

    fn into_vec(self) -> Vec<Edge> {
        self.edges
            .into_iter()
            .map(|((src, dst, kind), (confidence, line))| Edge {
                src,
                dst,
                kind,
                confidence,
                line,
            })
            .collect()
    }
}

fn language_of(file: &ProjectFile) -> &'static str {
    match file.class {
        FileClass::Code(lang, _) => lang.as_str(),
        FileClass::OtherCode(language) => language,
        _ => "other",
    }
}

/// A folder's id is its path plus `/`. The project root is `./`.
fn folder_id(dir: &str) -> String {
    if dir.is_empty() {
        "./".to_string()
    } else {
        format!("{dir}/")
    }
}

fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Graph ids for the definitions of one file: `path#Outer.inner`. If two
/// definitions would get the same id, later ones get `~2`, `~3`, ...
fn make_def_ids(file: &ProjectFile) -> Vec<String> {
    match &file.facts {
        Some(facts) => def_ids(&file.path, facts),
        None => Vec::new(),
    }
}

/// `make_def_ids` for a file's path and facts, as the store keeps them.
pub(crate) fn def_ids(path: &str, facts: &FileFacts) -> Vec<String> {
    let mut qualified: Vec<String> = Vec::with_capacity(facts.defs.len());
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut ids = Vec::with_capacity(facts.defs.len());
    for def in &facts.defs {
        // Parents always come before their children, so the parent's
        // qualified name is already known.
        let name = match (def.parent, &def.owner) {
            (Some(parent), _) => format!("{}.{}", qualified[parent], def.name),
            // A method written outside its type (Go, Rust `impl` blocks).
            (None, Some(owner)) => format!("{owner}.{}", def.name),
            (None, None) => def.name.clone(),
        };
        let count = seen.entry(name.clone()).or_insert(0);
        *count += 1;
        ids.push(if *count == 1 {
            format!("{path}#{name}")
        } else {
            format!("{path}#{name}~{count}")
        });
        qualified.push(name);
    }
    ids
}

#[cfg(test)]
mod tests;
