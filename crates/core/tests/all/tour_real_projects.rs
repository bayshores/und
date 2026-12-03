//! Tour and part tests modeled on real projects from issue #404.

use std::path::{Path, PathBuf};

use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("und-tour-404-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(full, content).unwrap();
}

fn tour_of(root: &Path) -> (GraphIndex, und_core::tour::Tour) {
    let report = scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: None,
        force: true,
    })
    .unwrap();
    let store = Store::open(&report.db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let tour = index.generated_tour();
    (index, tour)
}

#[test]
fn cobra_cli_project_with_go_mod_is_a_command_line_tool_and_folder_parts_phrase_cleanly() {
    let root = temp_project("cli-cli");
    write_file(
        &root,
        "go.mod",
        "module github.com/example/mycli\n\ngo 1.22.0\n\nrequire github.com/spf13/cobra v1.8.0\n",
    );
    write_file(
        &root,
        "cmd/gh/main.go",
        "package main\nfunc main() { run() }\nfunc run() {}\n",
    );
    write_file(
        &root,
        "cmd/gen-docs/main.go",
        "package main\nfunc main() {}\n",
    );
    write_file(&root, "api/client.go", "package api\nfunc Client() {}\n");
    write_file(
        &root,
        "pkg/cmd/root/root.go",
        "package root\nfunc Execute() {}\n",
    );

    let (index, tour) = tour_of(&root);
    let entries: Vec<&str> = index
        .entry_files()
        .iter()
        .map(|&i| index.nodes()[i].id.as_str())
        .collect();
    assert!(
        entries.contains(&"cmd/gh/main.go"),
        "expected cmd/gh/main.go in entry files: {entries:?}"
    );
    assert!(
        !entries.contains(&"pkg/cmd/root/root.go"),
        "pkg/cmd/root/root.go should not be an entry file: {entries:?}"
    );
    let about = tour
        .steps
        .iter()
        .find(|s| s.page.as_deref() == Some("about"))
        .unwrap();
    assert!(
        about.text.contains("command-line tool") || tour.explain.contains("command-line tool"),
        "expected command-line tool in tour:\nabout: {}\nexplain: {}",
        about.text,
        tour.explain
    );
    let starts = tour
        .steps
        .iter()
        .find(|s| s.page.as_deref() == Some("starts"))
        .expect("expected a 'starts' tour step");
    assert!(
        starts.text.contains("cmd/gh/main.go"),
        "expected starts step to mention cmd/gh/main.go: {}",
        starts.text
    );
    assert!(
        !tour.explain.contains("code in api/"),
        "did not expect folder fallback parts:\nexplain: {}",
        tour.explain
    );
    assert!(
        !tour.explain.contains("The cmd/"),
        "did not expect 'The cmd/':\nexplain: {}",
        tour.explain
    );
    drop(index);

    // Also verify directly that any folder-named part does not emit "The <folder>/ starts in ...".
    let folder_root = temp_project("cli-folder");
    write_file(
        &folder_root,
        "cmd/tool/main.go",
        "package main\nfunc main() {}\n",
    );
    let (_, folder_tour) = tour_of(&folder_root);
    let starts = folder_tour
        .steps
        .iter()
        .find(|s| s.page.as_deref() == Some("starts"))
        .expect("expected a 'starts' tour step");
    assert!(
        !starts.text.contains("The cmd/"),
        "starts text used 'The cmd/': {}",
        starts.text
    );
    assert!(
        starts
            .text
            .contains("Code in cmd/ starts in `cmd/tool/main.go`"),
        "expected clean folder phrasing in starts step: {}",
        starts.text
    );
    assert!(
        !folder_tour.explain.contains("The cmd/"),
        "explain used 'The cmd/': {}",
        folder_tour.explain
    );

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&folder_root);
}

#[test]
fn remix_indie_stack_starts_in_entry_and_root_not_mocks() {
    let root = temp_project("indie-stack");
    write_file(
        &root,
        "package.json",
        r#"{"name":"indie-stack","dependencies":{"@remix-run/node":"^2.0.0","react":"^18.0.0"}}"#,
    );
    write_file(
        &root,
        "mocks/index.js",
        "export function startMockServer() { return true; }\nstartMockServer();\n",
    );
    write_file(
        &root,
        "app/entry.server.tsx",
        "import { App } from './root';\nexport default function handleRequest() { return App(); }\n",
    );
    write_file(
        &root,
        "app/root.tsx",
        "export function App() { return 'ok'; }\n",
    );

    let (index, tour) = tour_of(&root);
    let entries: Vec<&str> = index
        .entry_files()
        .iter()
        .map(|&i| index.nodes()[i].id.as_str())
        .collect();
    assert!(
        !entries.contains(&"mocks/index.js"),
        "mocks/index.js should not be an entry file: {entries:?}"
    );
    assert!(
        entries.contains(&"app/entry.server.tsx"),
        "expected app/entry.server.tsx in entries: {entries:?}"
    );
    assert!(
        !tour.explain.contains("mocks/index.js"),
        "explain should not say app starts in mocks/index.js: {}",
        tour.explain
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn readme_description_stops_before_feature_list_subheading() {
    let root = temp_project("indie-readme");
    write_file(
        &root,
        "README.md",
        "\
> [!NOTE]
> See the newer templates repository.

# Remix Indie Stack

![The Remix Indie Stack](https://example.com/stack.png)

Learn more about [Remix Stacks](https://remix.run/stacks).

```sh
npx create-remix@latest --template remix-run/indie-stack
```

## What's in the stack

- SQLite database
- Authentication

Not a fan of bits of the stack? Fork it, change it, and use `npx create-remix --template your/repo`! Make it your own.

## Quickstart
",
    );
    write_file(
        &root,
        "package.json",
        r#"{"name":"indie-stack","dependencies":{"@remix-run/node":"^2.0.0","react":"^18.0.0"}}"#,
    );
    write_file(
        &root,
        "app/entry.server.tsx",
        "export default function handleRequest() { return 1; }\n",
    );

    let (_, tour) = tour_of(&root);
    let about = tour
        .steps
        .iter()
        .find(|s| s.page.as_deref() == Some("about"))
        .unwrap();
    assert!(
        !about.text.contains("Not a fan of bits of the stack"),
        "about text picked deep README callout:\n{}",
        about.text
    );
    assert!(
        !tour.explain.contains("Not a fan of bits of the stack"),
        "explain picked deep README callout:\n{}",
        tour.explain
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn flask_server_with_templates_inside_api_folder_is_one_server_part() {
    let root = temp_project("microblog-api");
    write_file(&root, "requirements.txt", "Flask==3.0.0\n");
    write_file(&root, "boot.sh", "#!/bin/sh\nflask run\n");
    write_file(
        &root,
        "api/app.py",
        "from flask import Flask\napp = Flask(__name__)\n",
    );
    write_file(&root, "api/users.py", "def register():\n    return 'ok'\n");
    write_file(
        &root,
        "api/templates/reset.html",
        "<html><body><p>Reset your password</p></body></html>\n",
    );

    let (index, tour) = tour_of(&root);
    let program_names: Vec<&str> = index
        .parts()
        .iter()
        .filter(|p| p.kind.is_program())
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(
        program_names,
        vec!["Server"],
        "expected a single Server part, got {program_names:?} (explain: {})",
        tour.explain
    );

    let _ = std::fs::remove_dir_all(&root);
}
