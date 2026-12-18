//! The data types shared by the whole program.
//!
//! There are two groups:
//! 1. "Facts": what we read out of ONE file on its own (definitions, imports,
//!    references). Facts are cached per file, keyed by the file's content hash.
//! 2. "Graph": nodes and edges for the whole project, built by linking the
//!    facts of all files together.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::manifest::Manifest;

// ---------------------------------------------------------------------------
// Facts (per file)
// ---------------------------------------------------------------------------

/// Everything we extracted from one source file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileFacts {
    pub defs: Vec<Def>,
    pub imports: Vec<Import>,
    pub exports: Vec<ExportName>,
    pub refs: Vec<Ref>,
    /// Variables, parameters and class fields whose type we can read
    /// directly from the code.
    #[serde(default)]
    pub var_types: Vec<VarType>,
    /// Go only: the name on the file's `package` line.
    #[serde(default)]
    pub package: Option<String>,
    /// What the file says about itself in the comment at its top, if it
    /// has one. Used as a description that costs nothing.
    #[serde(default)]
    pub doc: Option<String>,
    /// Requests the code sends to a server: `fetch("/scans")`.
    #[serde(default)]
    pub requests: Vec<HttpUse>,
    /// Web addresses the code answers: `@router.post("/scans")`.
    #[serde(default)]
    pub routes: Vec<HttpUse>,
    /// Exact line count of the file when extracted.
    #[serde(default)]
    pub loc: Option<u32>,
    /// Where the file keeps data in memory: `SCANS = {}` at the top of a
    /// module, or `static cache = new Map()` in a class.
    #[serde(default)]
    pub data: Vec<DataDef>,
    /// The places where a function names such data. See `extract/data.rs`.
    #[serde(default)]
    pub data_uses: Vec<DataUse>,
    /// The commands of a command-line tool that this file defines:
    /// `und scan`, `git remote add`. See `extract/commands.rs`.
    #[serde(default)]
    pub commands: Vec<CliCommand>,
    /// Commands this file defines whose name or whose handler the code
    /// does not show (a name made at run time, a handler that is never
    /// named). They are left out of `commands`, never guessed.
    #[serde(default)]
    pub commands_left_out: u32,
    /// Go only: the cobra commands of the file, before they are joined
    /// with the other files of the same package. A command of `add.go` is
    /// often added to the program's command in `root.go`, so the names of
    /// the commands of a Go file are only known with its whole package.
    /// `commands::by_file` makes them. See `extract/commands/go.rs`.
    #[serde(default)]
    pub cobra: Option<CobraFacts>,
    /// Dataset file paths read or written by this file (for example
    /// `pd.read_csv("data/clean.csv")` or `df.to_csv(...)`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_files: Vec<DataFileRef>,
    /// Extra local Python module search directories added dynamically at
    /// runtime via `sys.path.insert(...)` / `sys.path.append(...)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub python_sys_paths: Vec<String>,
}

/// One dataset read or write detected in source code (for example `read_csv`,
/// `to_csv`, `read_parquet`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataFileRef {
    /// Raw path literal from the code, normalized to `/` separators.
    pub path: String,
    pub access: DataAccess,
    pub line: u32,
    /// Index of the definition (or notebook section) containing this access.
    pub in_def: Option<usize>,
}

/// The `cobra.Command{..}` values of one Go file and how they are put
/// together, as far as the file shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CobraFacts {
    pub literals: Vec<CobraLiteral>,
    /// Each `parent.AddCommand(child)`.
    pub adds: Vec<CobraAdd>,
    /// The file calls `.Execute()` on a command: it runs the program.
    pub runs: bool,
}

/// One `cobra.Command{..}` of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CobraLiteral {
    /// The names other files of the package can use for it: a variable
    /// at the top of the file (`var addCmd = &cobra.Command{..}`), or a
    /// function that gives back only this command (`newAddCmd`).
    pub names: Vec<String>,
    /// The first word of `Use`, or `None` when it is not plain text.
    pub word: Option<String>,
    /// Where the command starts, counted from 1.
    pub line: u32,
    /// The code `Run` or `RunE` names, or `None` when there is none the
    /// code shows.
    pub handler: Option<CommandHandler>,
}

/// `parent.AddCommand(child)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CobraAdd {
    /// `None` when the code does not show which command it is
    /// (`cmd.Root().AddCommand(..)`).
    pub parent: Option<CobraRef>,
    pub child: CobraRef,
}

/// A command named in `AddCommand`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CobraRef {
    /// A literal of this file: its index into `CobraFacts::literals`.
    Here(usize),
    /// A name this file does not define: a variable or function of
    /// another file of the package, or of no file at all.
    Name(String),
    /// A function in another Go package: `repoCmd.NewCmdRepo()`.
    Qualified { qualifier: String, name: String },
    /// A name this file gives to more than one command.
    Unknown,
}

/// One command of a command-line tool, and the code that runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliCommand {
    /// The words a person types after the program's name: `scan`, or
    /// `pin add` for a command inside another one.
    pub name: String,
    /// Where the name is written, counted from 1.
    pub line: u32,
    pub handler: CommandHandler,
}

/// The code that runs a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandHandler {
    /// A definition of this file: its index into `FileFacts::defs`. The
    /// function itself: `@app.command() def scan()`.
    Def(usize),
    /// Code written right where the command is picked: a `match` arm
    /// with a block of code in it, or a function written in place
    /// (`.action(async () => { .. })`, `RunE: func(..) error { .. }`).
    /// Lines `first_line` to `last_line` of definition `def`, or of the
    /// top of the file when `def` is `None`.
    Inline {
        def: Option<usize>,
        first_line: u32,
        last_line: u32,
    },
    /// A function the code names: `run_scan(path)` in a `match` arm,
    /// `explain::run(..)`, or `set_defaults(func=handlers.scan)`. It may
    /// be in another file; `commands::handler_id` finds it.
    Named {
        /// The function's own name: `run`.
        name: String,
        /// The text in front of it: `explain` for `explain::run`,
        /// `handlers` for `handlers.scan`. `None` for a plain name.
        qualifier: Option<String>,
        line: u32,
        /// Index of the definition the name sits in, if any.
        in_def: Option<usize>,
    },
}

/// A module-level variable or constant (or a class-level static) whose
/// value is a collection or an object: `SCANS: dict[str, bytes] = {}`,
/// `const cache = new Map()`, `var users = map[string]User{}`,
/// `static NAMES: &[&str] = &[...]`. Plain numbers and texts are settings,
/// not data, and are left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataDef {
    pub name: String,
    pub shape: DataShape,
    /// For a class-level static: index (into `FileFacts::defs`) of its
    /// class. `None` means it is at the top level of the file.
    pub parent: Option<usize>,
    /// 1-based line numbers of the whole statement.
    pub start_line: u32,
    pub end_line: u32,
    pub exported: bool,
    /// The first line of the statement, e.g. `SCANS: dict[str, bytes] = {}`.
    pub signature: String,
    /// The comment written directly above it, if any.
    pub doc: Option<String>,
}

/// What kind of value a piece of data holds, as the code writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataShape {
    /// A built-in collection: a dict, list, set, map, array, slice, `Vec`.
    Collection,
    /// An object literal or a struct instance.
    Object,
}

impl DataShape {
    pub fn as_str(self) -> &'static str {
        match self {
            DataShape::Collection => "collection",
            DataShape::Object => "object",
        }
    }
}

/// One function naming a piece of data: `SCANS[scan_id] = file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataUse {
    /// The data's name as written: `SCANS`.
    pub name: String,
    /// For `scans.SCANS` or `Cache.items`: the text `scans` or `Cache`.
    pub qualifier: Option<String>,
    pub access: DataAccess,
    pub line: u32,
    /// Index of the definition this use sits inside.
    pub in_def: Option<usize>,
}

/// How a function uses a piece of data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataAccess {
    /// Names it without changing it, as far as the code shows.
    Read,
    /// Assigns to it or to a part of it: `SCANS[id] = file`, `del X[k]`.
    Write,
    /// Calls a method that changes a built-in collection: `items.append(x)`.
    /// A write when the data is a collection, a read otherwise, because the
    /// method of an object can be anything.
    Change,
}

/// A web address in the code: a request it sends, or one it answers.
/// See `extract/http.rs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpUse {
    /// `GET`, `POST`... `None` when the code does not say.
    pub method: Option<String>,
    /// The address, with each part that changes written `*`:
    /// `/scans/*/video`.
    pub path: String,
    pub line: u32,
    /// For a request: the definition it sits in. For an address: the
    /// definition that answers it.
    pub in_def: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefKind {
    Function,
    Method,
    Class,
    Interface,
    Type,
    Enum,
    #[serde(rename = "notebook_section")]
    NotebookSection,
}

impl DefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DefKind::Function => "function",
            DefKind::Method => "method",
            DefKind::Class => "class",
            DefKind::Interface => "interface",
            DefKind::Type => "type",
            DefKind::Enum => "enum",
            DefKind::NotebookSection => "notebook_section",
        }
    }

    /// Can this kind of definition be called like a function?
    pub fn is_callable(self) -> bool {
        matches!(self, DefKind::Function | DefKind::Method | DefKind::Class)
    }
}

/// Heuristic analytical pipeline stage inferred for a notebook section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PipelineStage {
    Data,
    Clean,
    Explore,
    Analyze,
    Model,
    Results,
}

impl PipelineStage {
    pub fn as_str(self) -> &'static str {
        match self {
            PipelineStage::Data => "data",
            PipelineStage::Clean => "clean",
            PipelineStage::Explore => "explore",
            PipelineStage::Analyze => "analyze",
            PipelineStage::Model => "model",
            PipelineStage::Results => "results",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PipelineStage::Data => "Data",
            PipelineStage::Clean => "Clean",
            PipelineStage::Explore => "Explore",
            PipelineStage::Analyze => "Analyze",
            PipelineStage::Model => "Model",
            PipelineStage::Results => "Results",
        }
    }
}

/// One definition (a function, class, method, ...) inside a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Def {
    pub name: String,
    pub kind: DefKind,
    /// Index (into `FileFacts::defs`) of the definition this one sits inside.
    /// `None` means it is at the top level of the file.
    pub parent: Option<usize>,
    /// 1-based line numbers.
    pub start_line: u32,
    pub end_line: u32,
    pub exported: bool,
    pub default_export: bool,
    /// The first line of the definition, e.g. `function add(a: number, b: number)`.
    pub signature: String,
    /// The comment written directly above the definition, if any.
    pub doc: Option<String>,
    /// For a method written outside its type: the name of that type.
    /// Go writes `func (s *Store) Save()`, Rust writes `impl Store { ... }`.
    #[serde(default)]
    pub owner: Option<String>,
    /// The type a function returns, when the code states it and we read
    /// it (Go and Rust). It tells us what `store` is in `store := Open()`.
    #[serde(default)]
    pub returns: Option<String>,
    /// Pipeline stage for `DefKind::NotebookSection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<PipelineStage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportKind {
    /// `import x from "./y"`
    Import,
    /// `export { x } from "./y"`
    ReExport,
    /// `const x = require("./y")`
    Require,
    /// `await import("./y")`
    Dynamic,
}

/// One import statement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Import {
    /// The text inside the quotes, e.g. `./utils` or `react`.
    pub source: String,
    pub kind: ImportKind,
    pub line: u32,
    pub names: Vec<ImportName>,
}

/// One name brought in by an import.
///
/// `import { a as b } from "./x"` gives `name = "a"`, `local = "b"`.
/// `import d from "./x"` gives `name = "default"`, `local = "d"`.
/// `import * as ns from "./x"` gives `name = "*"`, `local = "ns"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportName {
    pub name: String,
    pub local: String,
}

/// `export { local as exported }` with no `from`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportName {
    pub local: String,
    pub exported: String,
}

/// "The variable `name` holds a `type_name`."
///
/// `type_name` is a type's name (`Cart`, or `shop::Cart` for a type reached
/// through a module), or `call:open` for "whatever `open()` returns".
///
/// Read from `const cart = new Cart()`, from `cart: Cart`, and from class
/// fields. It lets us link `cart.add()` to `Cart.add`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VarType {
    pub name: String,
    pub type_name: String,
    /// Index of the definition the variable is declared inside, if any.
    pub in_def: Option<usize>,
    /// `true` for a class field, which is used as `this.name`.
    pub field: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    /// `foo()` or `obj.foo()`
    Call,
    /// `new Foo()`
    New,
    /// `<Foo />` in JSX
    Jsx,
    /// `class A extends Foo`
    Extends,
    /// `class A implements Foo`
    Implements,
}

/// One place where the code refers to a name (calls it, extends it, ...).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ref {
    pub name: String,
    pub kind: RefKind,
    /// For `obj.foo()`: the text `obj`, but only when it is `this`, `super`,
    /// a plain name, or `this.field`. For `a.b.foo()` or `f().foo()` this is
    /// `Some("")`. For a plain `foo()` this is `None`.
    pub receiver: Option<String>,
    pub line: u32,
    /// Index of the definition this reference sits inside, if any.
    pub in_def: Option<usize>,
    /// Rust's `impl Save for Store` is about `Store` without sitting
    /// inside it. This is that type's name.
    #[serde(default)]
    pub owner: Option<String>,
}

// ---------------------------------------------------------------------------
// Graph (whole project)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    /// A folder.
    Module,
    /// A source code file (or structured dataset when `subkind == Some("dataset")`).
    File,
    /// A Markdown or text document.
    Document,
    /// A configuration file (JSON, YAML, TOML, ...).
    Config,
    /// A function, method, or notebook section (`subkind == Some("notebook_section:...")`).
    Function,
    Class,
    /// Data a module or class keeps in memory. See `DataDef`.
    Data,
}

impl NodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NodeKind::Module => "module",
            NodeKind::File => "file",
            NodeKind::Document => "document",
            NodeKind::Config => "config",
            NodeKind::Function => "function",
            NodeKind::Class => "class",
            NodeKind::Data => "data",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    /// Stable text id. A file's id is its path (`src/a.ts`). A symbol's id is
    /// `path#Name` (`src/a.ts#Cart.add`). A folder's id ends in `/`.
    pub id: String,
    pub kind: NodeKind,
    /// Extra detail: `method`, `interface`, `enum`, or the language of a file.
    pub subkind: Option<String>,
    pub name: String,
    /// Path of the file this node is (or is inside). `None` for folders.
    pub path: Option<String>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// Id of the node that contains this one.
    pub parent: Option<String>,
    pub exported: bool,
    pub signature: Option<String>,
    /// What the code says about itself: the comment above a function, or
    /// the comment at the top of a file.
    pub doc: Option<String>,
    /// For a file without such a comment: a description written by an AI
    /// (`und enrich-apply`). Empty again once the file changes.
    #[serde(default)]
    pub summary: Option<String>,
    /// Exact line count of the file or symbol span when known.
    #[serde(default)]
    pub loc: Option<u32>,
    /// A hash of the function's or class's own lines, kept by the scan
    /// (see `body_hash`). `None` when it is not known: a node that is not a
    /// function or class, or a map saved before the hash existed. Not
    /// knowing is never the same as having changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_hash: Option<String>,
}

impl Node {
    /// True when this node represents a Jupyter notebook file (`.ipynb`).
    pub fn is_notebook(&self) -> bool {
        self.kind == NodeKind::File && self.subkind.as_deref() == Some("notebook")
    }

    /// True when this node represents a structured dataset file (`.csv`,
    /// `.tsv`, `.parquet`, `.feather`).
    pub fn is_dataset(&self) -> bool {
        self.kind == NodeKind::File && self.subkind.as_deref() == Some("dataset")
    }

    /// True when this node represents a Markdown-headed section inside a
    /// Jupyter notebook.
    pub fn is_notebook_section(&self) -> bool {
        self.kind == NodeKind::Function
            && self
                .subkind
                .as_deref()
                .is_some_and(|s| s == "notebook_section" || s.starts_with("notebook_section:"))
    }

    /// Encodes the `Node::subkind` value for a `DefKind::NotebookSection` node.
    pub fn notebook_section_subkind(stage: Option<PipelineStage>) -> String {
        match stage {
            Some(stage) => format!("notebook_section:{}", stage.as_str()),
            None => "notebook_section".to_string(),
        }
    }

    /// Pipeline stage label (`"data"`, `"clean"`, `"explore"`, `"analyze"`,
    /// `"model"`, `"results"`) for a `NotebookSection` node, if present.
    pub fn notebook_stage(&self) -> Option<&str> {
        self.subkind
            .as_deref()
            .and_then(|s| s.strip_prefix("notebook_section:"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Contains,
    Imports,
    Calls,
    /// A component rendering another component in JSX (`<Button />`).
    Renders,
    Inherits,
    Implements,
    TestedBy,
    /// A web app's request answered by this server code: matched by its
    /// web address, so always `Inferred`.
    Requests,
    /// A function naming a piece of data without changing it.
    Reads,
    /// A function changing a piece of data.
    Writes,
}

impl EdgeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EdgeKind::Contains => "contains",
            EdgeKind::Imports => "imports",
            EdgeKind::Calls => "calls",
            EdgeKind::Renders => "renders",
            EdgeKind::Inherits => "inherits",
            EdgeKind::Implements => "implements",
            EdgeKind::TestedBy => "tested_by",
            EdgeKind::Requests => "requests",
            EdgeKind::Reads => "reads",
            EdgeKind::Writes => "writes",
        }
    }
}

/// How sure we are that an edge is real.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// We followed the import or the scope and found the exact target.
    Exact,
    /// We do not know the object a method is called on, but exactly one
    /// method with that name is in sight of the caller, so we linked to
    /// it without proof.
    Inferred,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Confidence::Exact => "exact",
            Confidence::Inferred => "inferred",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edge {
    pub src: String,
    pub dst: String,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Names an AI gave to groups of files on the map, by the key of each
    /// group (see `view.rs`). Empty until someone asks for them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_names: BTreeMap<String, GroupName>,
    /// What the project's manifests (`package.json`, `Cargo.toml`...) say
    /// about its programs. See `manifest.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifests: Vec<Manifest>,
    /// Folder -> the first paragraph of its README, as plain text. The
    /// project's own folder is the empty text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub readmes: BTreeMap<String, String>,
}

/// What an AI called a group of files that use each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupName {
    /// A few plain words, like "Conversation display".
    pub name: String,
    /// One sentence about what the files do together.
    pub about: Option<String>,
}
