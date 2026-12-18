//! Decides what kind of file a path is, based on its name.

use serde::{Deserialize, Serialize};

/// A language we can read the structure of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    TypeScript,
    JavaScript,
    Python,
    Rust,
    Go,
    Notebook,
    Java,
    C,
    Cpp,
    CSharp,
    Ruby,
    Php,
    Swift,
    Kotlin,
    Vue,
    Svelte,
    Astro,
    Sql,
}

impl Lang {
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::TypeScript => "typescript",
            Lang::JavaScript => "javascript",
            Lang::Python => "python",
            Lang::Rust => "rust",
            Lang::Go => "go",
            Lang::Notebook => "notebook",
            Lang::Java => "java",
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::CSharp => "csharp",
            Lang::Ruby => "ruby",
            Lang::Php => "php",
            Lang::Swift => "swift",
            Lang::Kotlin => "kotlin",
            Lang::Vue => "vue",
            Lang::Svelte => "svelte",
            Lang::Astro => "astro",
            Lang::Sql => "sql",
        }
    }
}

/// Which tree-sitter grammar (or structured extractor) parses a file. Two files
/// of the same language can need different grammars (`.ts` and `.tsx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grammar {
    TypeScript,
    /// Also used for `.js` and `.jsx`: the TSX grammar accepts plain
    /// JavaScript and JSX.
    Tsx,
    Python,
    Rust,
    Go,
    Java,
    C,
    Cpp,
    CSharp,
    Ruby,
    Php,
    Swift,
    Kotlin,
    Vue,
    Svelte,
    Astro,
    Sql,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClass {
    /// Source code in a language we fully support.
    Code(Lang, Grammar),
    /// Source code in a language we do not read the structure of yet. The
    /// file still appears in the graph. The text is the language name.
    OtherCode(&'static str),
    /// Structured data file (`.csv`, `.tsv`, `.parquet`, `.feather`).
    Dataset,
    Document,
    Config,
}

/// Returns `None` for files that should not be in the graph at all
/// (images, lock files, minified bundles, ...).
pub fn classify(path: &str) -> Option<FileClass> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let lower = file_name.to_ascii_lowercase();

    // Generated or noisy files.
    const SKIP_NAMES: &[&str] = &[
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "cargo.lock",
        "poetry.lock",
        "uv.lock",
        "go.sum",
        "composer.lock",
        "gemfile.lock",
        "bun.lockb",
    ];
    if SKIP_NAMES.contains(&lower.as_str()) {
        return None;
    }
    if lower == "go.mod" {
        return Some(FileClass::Config);
    }
    if lower.ends_with(".min.js") || lower.ends_with(".min.css") || lower.ends_with(".map") {
        return None;
    }

    let ext = match lower.rsplit_once('.') {
        Some((_, ext)) => ext,
        None => {
            return match lower.as_str() {
                "dockerfile" | "makefile" | "justfile" => Some(FileClass::Config),
                _ => None,
            }
        }
    };

    Some(match ext {
        "ts" | "mts" | "cts" => FileClass::Code(Lang::TypeScript, Grammar::TypeScript),
        "tsx" => FileClass::Code(Lang::TypeScript, Grammar::Tsx),
        "js" | "jsx" | "mjs" | "cjs" => FileClass::Code(Lang::JavaScript, Grammar::Tsx),

        "py" => FileClass::Code(Lang::Python, Grammar::Python),
        "ipynb" => FileClass::Code(Lang::Notebook, Grammar::Python),
        "rs" => FileClass::Code(Lang::Rust, Grammar::Rust),
        "go" => FileClass::Code(Lang::Go, Grammar::Go),
        "java" => FileClass::Code(Lang::Java, Grammar::Java),
        "kt" | "kts" => FileClass::Code(Lang::Kotlin, Grammar::Kotlin),
        "rb" => FileClass::Code(Lang::Ruby, Grammar::Ruby),
        "php" => FileClass::Code(Lang::Php, Grammar::Php),
        "swift" => FileClass::Code(Lang::Swift, Grammar::Swift),
        "c" | "h" => FileClass::Code(Lang::C, Grammar::C),
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => FileClass::Code(Lang::Cpp, Grammar::Cpp),
        "cs" => FileClass::Code(Lang::CSharp, Grammar::CSharp),
        "sql" => FileClass::Code(Lang::Sql, Grammar::Sql),
        "vue" => FileClass::Code(Lang::Vue, Grammar::Vue),
        "svelte" => FileClass::Code(Lang::Svelte, Grammar::Svelte),
        "astro" => FileClass::Code(Lang::Astro, Grammar::Astro),

        "zig" => FileClass::OtherCode("zig"),
        "scala" => FileClass::OtherCode("scala"),
        "dart" => FileClass::OtherCode("dart"),
        "ex" | "exs" => FileClass::OtherCode("elixir"),
        "lua" => FileClass::OtherCode("lua"),
        "sh" | "bash" | "zsh" => FileClass::OtherCode("shell"),
        "graphql" | "gql" => FileClass::OtherCode("graphql"),
        "proto" => FileClass::OtherCode("protobuf"),
        "tf" | "tfvars" => FileClass::OtherCode("terraform"),
        "css" | "scss" | "less" => FileClass::OtherCode("css"),
        "html" | "htm" => FileClass::OtherCode("html"),

        "csv" | "tsv" | "parquet" | "feather" => FileClass::Dataset,

        "md" | "mdx" | "rst" | "txt" => FileClass::Document,

        "json" | "jsonc" | "yaml" | "yml" | "toml" | "ini" | "env" => FileClass::Config,

        _ => return None,
    })
}

/// True when `ext` (case-insensitive, without leading dot) is a structured
/// dataset file extension recognized by `classify`.
pub fn is_dataset_ext(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("csv")
        || ext.eq_ignore_ascii_case("tsv")
        || ext.eq_ignore_ascii_case("parquet")
        || ext.eq_ignore_ascii_case("feather")
}

/// True when `path` is a binary columnar dataset format whose row count cannot
/// be estimated by counting line breaks.
pub fn is_binary_dataset(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        ext.eq_ignore_ascii_case("parquet") || ext.eq_ignore_ascii_case("feather")
    })
}

/// Folders that hold tests, or sample data for tests.
const TEST_FOLDERS: &[&str] = &[
    "__tests__",
    "tests",
    "test",
    "fixtures",
    "__fixtures__",
    "__mocks__",
    "mocks",
    "testdata",
];

/// Is this path a test file, or data for tests? Used for `tested_by` edges.
pub fn is_test_path(path: &str) -> bool {
    let orig_name = path.rsplit('/').next().unwrap_or(path);
    let lower = path.to_ascii_lowercase();
    let (folders, file_name) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let stem = file_name.split('.').next().unwrap_or(file_name);
    folders.split('/').any(|folder| TEST_FOLDERS.contains(&folder))
        // `tests.rs`, `tests.py`
        || matches!(stem, "tests" | "test" | "conftest")
        || file_name.ends_with("_test.rs")
        || file_name.contains(".test.")
        || file_name.contains(".spec.")
        || file_name.starts_with("test_")
        || file_name.ends_with("_test.go")
        || file_name.ends_with("_test.py")
        || file_name.ends_with("_spec.rb")
        || file_name.ends_with("_test.rb")
        || file_name.ends_with("_test.c")
        || file_name.ends_with("_test.cpp")
        || orig_name.ends_with("Test.java")
        || orig_name.ends_with("Tests.java")
        || orig_name.ends_with("Test.kt")
        || orig_name.ends_with("Tests.cs")
        || orig_name.ends_with("Test.cs")
        || orig_name.ends_with("Test.php")
        || orig_name.ends_with("Tests.swift")
}
