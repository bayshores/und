//! The commands of a command-line tool, each with the function that runs
//! it: the samples in `fixtures/cli-rust` and `fixtures/cli-python`, and
//! und's own command-line tool.

use std::path::{Path, PathBuf};

use und_core::commands::handler_id;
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
    for (path, file) in store.cached_files().unwrap() {
        let facts: FileFacts = serde_json::from_str(&file.facts_json).unwrap();
        left_out += facts.commands_left_out;
        for command in &facts.commands {
            let handler = handler_id(&index, &path, &facts, command)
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
