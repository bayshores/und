//! The commands of a command-line tool, each with the function that runs
//! it: the samples in `fixtures/cli-*`, and und's own command-line tool.

use std::path::{Path, PathBuf};

use und_core::commands::{by_file, find_commands, handler_id};
use und_core::model::FileFacts;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

/// Each command of the project in `root` as `name -> handler`, sorted,
/// and how many commands were left out.
fn commands_of(root: &Path, label: &str) -> (Vec<String>, u32) {
    let db = std::env::temp_dir().join(format!("und-commands-{label}-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: Some(db.clone()),
        force: true,
    })
    .unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let store = Store::open(&db).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let mut found = Vec::new();
    let mut left_out = 0;
    let facts: Vec<(String, FileFacts)> = store
        .cached_files()
        .unwrap()
        .into_iter()
        .map(|(path, file)| (path, serde_json::from_str(&file.facts_json).unwrap()))
        .collect();
    for (path, defined) in by_file(&facts) {
        let facts = &facts.iter().find(|(p, _)| *p == path).unwrap().1;
        left_out += defined.left_out;
        for command in &defined.commands {
            let handler = handler_id(&index, &path, facts, command)
                .unwrap_or_else(|| "(not found)".to_string());
            found.push(format!("{} -> {handler}", command.name));
        }
    }
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
    found.sort();
    (found, left_out)
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

#[test]
fn a_rust_tool_s_commands_lead_to_the_functions_that_run_them() {
    let (found, left_out) = commands_of(&fixture("cli-rust"), "rust");
    assert_eq!(
        found,
        [
            "add -> src/main.rs#add_note",
            "list -> src/main.rs#print_notes",
            "reindex -> src/catalog.rs#rebuild",
            "tag remove -> src/main.rs#main",
        ]
    );
    // `Plugin` takes any word typed at run time.
    assert_eq!(left_out, 1);
}

#[test]
fn a_python_tool_s_commands_lead_to_the_functions_that_run_them() {
    let (found, left_out) = commands_of(&fixture("cli-python"), "python");
    assert_eq!(
        found,
        [
            "add -> notes/argparse_cli.py#add_note",
            "export-all -> notes/click_cli.py#export_all",
            "import -> notes/click_cli.py#import_notes",
            "show -> notes/handlers.py#show_note",
        ]
    );
    // The parsers made in a loop over `PLUGINS`.
    assert_eq!(left_out, 1);
}

#[test]
fn a_go_tool_with_one_file_for_each_command_is_put_together_by_package() {
    // `cobra-cli`'s layout: `rootCmd` in `cmd/root.go`, each command in
    // its own file, added to its parent in `init`.
    let (found, left_out) = commands_of(&fixture("cli-go-files"), "go-files");
    // `done` runs a function written in place at the top of its file.
    assert_eq!(
        found,
        [
            "add -> cmd/add.go#runAdd",
            "done -> cmd/done.go",
            "list -> cmd/list.go#runList",
            "remote add -> cmd/remote_add.go#addRemote",
        ]
    );
    assert_eq!(left_out, 0);

    let (lines, shared, odd) = joined(&fixture("cli-go-files"), "go-files-joined");
    assert_eq!(
        lines,
        [
            "add | cmd/add.go#runAdd:17 | store/store.go | cmd/add.go#runAdd:18 > store/store.go#Add:10",
            "done | cmd/done.go:10 | store/store.go | cmd/done.go:11 > store/store.go#Done:15",
            "list | cmd/list.go#runList:19 | store/store.go | cmd/list.go#runList:20 > store/store.go#All:5",
            "remote add | cmd/remote_add.go#addRemote:17 | store/store.go | cmd/remote_add.go#addRemote:18 > store/store.go#AddRemote:20",
        ]
    );
    assert_eq!((shared, odd), (None, None));
}

/// und's own commands. A new command fails this test until it is added
/// here, so the list stays the real one.
#[test]
fn und_s_own_commands_are_found() {
    let cli = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../cli");
    let (found, left_out) = commands_of(&cli, "und");
    // `mcp`, `prompt-pack` and the `trail` commands run code written
    // right in the `match` arm that picks them.
    assert_eq!(
        found,
        [
            "agents-note -> src/main.rs#run_agents_note",
            "diff -> src/main.rs#run_diff",
            "enrich-apply -> src/main.rs#run_enrich_apply",
            "enrich-plan -> src/main.rs#run_enrich_plan",
            "explain -> src/explain.rs#run",
            "export -> src/main.rs#run_export",
            "mcp -> src/main.rs#command",
            "pack -> src/main.rs#run_pack",
            "pin add -> src/pins.rs#add",
            "pin list -> src/pins.rs#list",
            "pin remove -> src/pins.rs#remove",
            "prompt-pack -> src/main.rs#command",
            "query -> src/main.rs#run_query",
            "rehearse -> src/main.rs#run_rehearse",
            "scan -> src/main.rs#run_scan",
            "screenshot add -> src/screens.rs#add",
            "screenshot list -> src/screens.rs#list",
            "screenshot remove -> src/screens.rs#remove",
            "serve -> src/main.rs#run_serve",
            "tour -> src/main.rs#run_tour",
            "trail clear -> src/main.rs#run_trail",
            "trail record -> src/main.rs#run_trail",
            "trail show -> src/main.rs#run_trail",
        ]
    );
    assert_eq!(left_out, 0);
}

/// Each command with where it leads, as text, and the two facts.
fn joined(root: &Path, label: &str) -> (Vec<String>, Option<String>, Option<String>) {
    let db = std::env::temp_dir().join(format!("und-joined-{label}-{}.db", std::process::id()));
    scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: Some(db.clone()),
        force: true,
    })
    .unwrap();
    let store = Store::open(&db).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let found = find_commands(&index, &store).unwrap();
    let again = find_commands(&index, &store).unwrap();
    assert_eq!(found, again, "the same input gives the same result");
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
    let id = |node: usize| index.nodes()[node].id.clone();
    let place = |place: &und_core::requests::CodePlace| match place.function {
        Some(function) => format!("{}:{}", id(function), place.line),
        None => format!("{}:{}", id(place.file), place.line),
    };
    let lines = found
        .commands
        .iter()
        .map(|command| {
            let chain: Vec<String> = command.chain.iter().map(place).collect();
            format!(
                "{} | {} | {} | {}",
                command.name,
                place(&command.handler),
                command.first_library_file.map(id).unwrap_or_default(),
                chain.join(" > ")
            )
        })
        .collect();
    let shared = found
        .shared
        .map(|shared| format!("{}:{} x{}", id(shared.function), shared.line, shared.count));
    let odd = found
        .odd_one
        .map(|number| found.commands[number].name.clone());
    (lines, shared, odd)
}

#[test]
fn a_rust_tool_s_commands_lead_into_its_other_files() {
    let (lines, shared, odd) = joined(&fixture("cli-rust"), "rust");
    // The project is one crate, so its library side is its own files
    // other than `main.rs`. `tag remove` is run by code in a `match` arm:
    // only the calls on the arm's lines count.
    assert_eq!(
        lines,
        [
            "add | src/main.rs#add_note:57 | src/store.rs | src/main.rs#add_note:58 > src/store.rs#Note.new:9",
            "list | src/main.rs#print_notes:61 | src/store.rs | src/main.rs#print_notes:62 > src/store.rs#all:17",
            "reindex | src/catalog.rs#rebuild:6 | src/catalog.rs | src/catalog.rs#rebuild:6",
            "tag remove | src/main.rs#main:46 | src/store.rs | src/main.rs#main:47 > src/store.rs#all:17",
        ]
    );
    // `store::all` is reached by two commands, fewer than three; and three
    // commands lead to `store.rs`, not named like them.
    assert_eq!((shared, odd), (None, None));
}

/// und's own tool, with its library (`crates/core`) and the other crates.
/// The board shows "all 6 of these open the saved map" and "und diff is
/// the odd one"; the real code gives the first and not the second.
#[test]
fn und_s_commands_lead_into_und_core() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let (lines, shared, odd) = joined(&crates, "und");
    let first_files: Vec<String> = lines
        .iter()
        .map(|line| {
            let parts: Vec<&str> = line.split(" | ").collect();
            format!("{} {}", parts[0], parts[2])
        })
        .collect();
    assert_eq!(
        first_files,
        [
            "agents-note core/src/project_file.rs",
            "diff core/src/impact.rs",
            "enrich-apply core/src/store.rs",
            "enrich-plan core/src/scan.rs",
            "explain core/src/scan.rs",
            "export core/src/scan.rs",
            "mcp ",
            "pack core/src/store.rs",
            "pin add core/src/pins.rs",
            "pin list core/src/pins.rs",
            "pin remove core/src/pins.rs",
            "prompt-pack core/src/store.rs",
            "query core/src/store.rs",
            "rehearse core/src/scan.rs",
            "scan core/src/store.rs",
            "screenshot add core/src/screens.rs",
            "screenshot list core/src/screens.rs",
            "screenshot remove core/src/screens.rs",
            "serve core/src/scan.rs",
            "tour core/src/scan.rs",
            "trail clear core/src/trail.rs",
            "trail record core/src/trail.rs",
            "trail show core/src/trail.rs",
        ]
    );
    let shared = shared.expect("most commands open the saved map");
    assert!(
        shared.starts_with("core/src/store.rs#Store.open:"),
        "{shared}"
    );
    // Many commands lead first to a file not named like them.
    assert_eq!(odd, None);
}

#[test]
fn a_typescript_tool_s_commands_lead_to_the_functions_that_run_them() {
    let (found, left_out) = commands_of(&fixture("cli-typescript"), "typescript");
    // `list` and `show` are run by arrow functions written in place: the
    // code at the top of `commander.ts`, and the code around the yargs
    // chain of `yargs.ts`.
    assert_eq!(
        found,
        [
            "add -> src/notes.ts#saveNote",
            "count -> src/yargs.ts#countNotes",
            "list -> src/commander.ts",
            "show -> src/yargs.ts",
        ]
    );
    // A commander name read from the environment, a yargs name made by a
    // template with a value in it.
    assert_eq!(left_out, 2);

    let (lines, shared, odd) = joined(&fixture("cli-typescript"), "typescript-joined");
    assert_eq!(
        lines,
        [
            "add | src/notes.ts#saveNote:7 | src/notes.ts | src/notes.ts#saveNote:7",
            "count | src/yargs.ts#countNotes:7 | src/notes.ts | src/yargs.ts#countNotes:8 > src/notes.ts#allNotes:3",
            "list | src/commander.ts:14 | src/notes.ts | src/commander.ts:15 > src/notes.ts#allNotes:3",
            "show | src/yargs.ts:17 | src/notes.ts | src/yargs.ts:18 > src/notes.ts#allNotes:3",
        ]
    );
    assert_eq!(shared.as_deref(), Some("src/notes.ts#allNotes:3 x3"));
    assert_eq!(odd, None);
}

#[test]
fn a_go_tool_s_commands_lead_to_the_functions_that_run_them() {
    let (found, left_out) = commands_of(&fixture("cli-go"), "go");
    // `export` is run by a function of the same package in another file;
    // `list` by a function written in place inside `newListCmd`.
    assert_eq!(
        found,
        [
            "add -> main.go#runAdd",
            "export -> export.go#exportNotes",
            "list -> main.go#newListCmd",
        ]
    );
    // `Use` read from the environment.
    assert_eq!(left_out, 1);

    let (lines, shared, odd) = joined(&fixture("cli-go"), "go-joined");
    assert_eq!(
        lines,
        [
            "add | main.go#runAdd:41 | store/store.go | main.go#runAdd:42 > store/store.go#Save:10",
            "export | export.go#exportNotes:11 | store/store.go | export.go#exportNotes:12 > store/store.go#All:5",
            "list | main.go#newListCmd:22 | store/store.go | main.go#newListCmd:23 > store/store.go#All:5",
        ]
    );
    assert_eq!((shared, odd), (None, None));
}
