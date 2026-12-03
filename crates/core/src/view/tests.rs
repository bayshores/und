use std::path::Path;

use super::groups::FileGroup;
use super::{GraphIndex, ROOT_VIEW};
use crate::extract::extract;
use crate::lang::{classify, FileClass};
use crate::manifest::{Family, Manifest};
use crate::model::{Graph, GroupName};
use crate::resolve::{build_graph, ProjectFile};

fn graph_of(sources: &[(&str, &str)]) -> Graph {
    let mut files: Vec<ProjectFile> = sources
        .iter()
        .map(|(path, source)| {
            let class = classify(path).expect("test file has a known extension");
            let facts = match class {
                FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                _ => None,
            };
            ProjectFile {
                path: path.to_string(),
                class,
                facts,
                loc: Some(crate::extract::count_lines(source)),
            }
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut graph = build_graph(Path::new("/does/not/exist"), &files).graph;
    // The components are a web app, the helpers a library. Code in other
    // folders has no manifest, so it gets a part per top folder.
    let manifest = |folder: &str, deps: &[&str]| Manifest {
        folder: folder.to_string(),
        file: format!("{folder}package.json"),
        family: Family::Js,
        name: None,
        deps: deps.iter().map(|dep| dep.to_string()).collect(),
        program: false,
    };
    graph.manifests = vec![
        manifest("src/components/", &["react"]),
        manifest("src/utils/", &[]),
    ];
    graph
}

fn index_of(sources: &[(&str, &str)]) -> GraphIndex {
    GraphIndex::new(graph_of(sources))
}

/// `index_of` with one manifest for the whole project, so all its code
/// is one part: "Library".
fn index_in_one_part(sources: &[(&str, &str)]) -> GraphIndex {
    let mut graph = graph_of(sources);
    graph.manifests.push(Manifest {
        folder: String::new(),
        file: "package.json".to_string(),
        family: Family::Js,
        name: None,
        deps: Vec::new(),
        program: false,
    });
    GraphIndex::new(graph)
}

const PROJECT: &[(&str, &str)] = &[
    (
        "src/components/Button.tsx",
        "import { format } from \"../utils/format\";\nexport function Button() { return format(1); }\n",
    ),
    (
        "src/components/Page.tsx",
        "import { Button } from \"./Button\";\nexport function Page() { return <Button />; }\n",
    ),
    (
        "src/utils/format.ts",
        "export function format(n) { return pad(n); }\nfunction pad(n) { return n; }\n",
    ),
    ("README.md", "# Demo\n"),
];

#[test]
fn the_root_view_shows_parts_and_the_arrows_between_them() {
    let index = index_of(PROJECT);
    let view = index.view(ROOT_VIEW).unwrap();
    let ids: Vec<&str> = view.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["layer:web-app", "layer:library", "layer:docs"]);

    // Button imports format and calls it: two graph edges, one arrow.
    let arrow = view
        .edges
        .iter()
        .find(|e| e.src == "layer:web-app" && e.dst == "layer:library")
        .unwrap();
    assert_eq!(arrow.count, 2);
    assert_eq!(arrow.kinds, vec!["calls", "imports"]);
    assert!(!arrow.inferred_only);

    // The UI layer uses the utility layer, so it is drawn above it.
    let y = |id: &str| view.nodes.iter().find(|n| n.id == id).unwrap().y;
    assert!(y("layer:web-app") < y("layer:library"));
}

#[test]
fn a_layer_view_shows_its_files() {
    let index = index_of(PROJECT);
    let view = index.view("layer:web-app").unwrap();
    let ids: Vec<&str> = view.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["src/components/Button.tsx", "src/components/Page.tsx"]
    );
    assert_eq!(view.edges.len(), 1, "Page -> Button");
    // Button's connection to the utility layer leaves this view.
    let button = &view.nodes[0];
    assert_eq!(button.outside_out, 2);
    assert_eq!(button.opens.as_deref(), Some("src/components/Button.tsx"));
}

#[test]
fn the_tests_view_describes_what_its_folders_check() {
    let mut graph = graph_of(&[
        ("src/components/Button.tsx", "export function Button() {}"),
        ("src/utils/format.ts", "export function format() {}"),
        (
            "checks/button.test.ts",
            "import { Button } from '../src/components/Button';\n\
             import { format } from '../src/utils/format';",
        ),
        (
            "checks/format.test.ts",
            "import { format } from '../src/utils/format';",
        ),
        ("other/alone.test.ts", "export function test() {}"),
    ]);
    graph.readmes.insert(
        "checks/".into(),
        "This README describes the program.".into(),
    );
    let index = GraphIndex::new(graph);
    let tests = index.view("layer:test").unwrap();
    // Each program has one file the tests use. The web app comes first
    // in the top view, even though both tests use the library's file.
    assert_eq!(tests.nodes[0].label, "checks/");
    assert_eq!(
        tests.nodes[0].description.as_deref(),
        Some("Checks the web app.")
    );
    // Tests that use no program's files list what they hold.
    assert_eq!(tests.nodes[1].label, "other/");
    assert_eq!(
        tests.nodes[1].description.as_deref(),
        Some("Holds alone.test.ts.")
    );
}

#[test]
fn the_test_stop_keeps_the_biggest_folders_when_their_names_are_long() {
    let mut paths = vec!["big/test_a.ts".to_string(), "big/test_b.ts".to_string()];
    for name in ['a', 'b', 'c', 'd'] {
        paths.push(format!("{}/test.ts", name.to_string().repeat(200)));
    }
    let sources: Vec<_> = paths.iter().map(|path| (path.as_str(), "")).collect();
    let tour = index_of(&sources).generated_tour();
    let stop = tour.steps.last().unwrap();
    assert_eq!(stop.view, "layer:test");
    assert!(stop.text.contains("5 folders: `big/` (2 files),"));
    assert!(stop.text.ends_with("and 2 more folders."), "{}", stop.text);
    assert!(stop.text.chars().count() < crate::tour::TEXT_LIMIT);
}

#[test]
fn the_test_stop_names_the_selected_tests_folder_when_it_stops_on_a_file() {
    let sources = [
        ("tests/test_a.ts", ""),
        ("one/test.ts", ""),
        ("two/test.ts", ""),
        ("three/test.ts", ""),
        ("four/test.ts", ""),
        ("five/test.ts", "import '../src/utils/format';"),
        ("src/utils/format.ts", "export function format() {}"),
    ];
    let tour = index_of(&sources[..1]).generated_tour();
    let stop = tour.steps.last().unwrap();
    assert_eq!(stop.node.as_deref(), Some("tests/test_a.ts"));
    assert!(stop.text.ends_with("It is in `tests/`."));

    let tour = index_of(&sources).generated_tour();
    let stop = tour.steps.last().unwrap();
    assert_eq!(stop.node.as_deref(), Some("five/test.ts"));
    assert_eq!(stop.view, "layer:test|five/");
    assert!(stop.text.ends_with("This test is in `five/`."));
}

#[test]
fn a_file_view_shows_its_symbols() {
    let index = index_of(PROJECT);
    let view = index.view("src/utils/format.ts").unwrap();
    let labels: Vec<&str> = view.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, vec!["format", "pad"]);
    assert_eq!(view.edges.len(), 1, "format -> pad");
    let crumbs: Vec<&str> = view.breadcrumb.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(crumbs, vec!["Project", "Library", "format.ts"]);
}

#[test]
fn big_layers_are_grouped_by_folder() {
    // 30 files in each of two folders: more than fit in one flat view.
    let mut sources: Vec<(String, String)> = Vec::new();
    for folder in ["alpha", "beta"] {
        for n in 0..30 {
            sources.push((
                format!("pkg/src/{folder}/f{n:02}.ts"),
                "export function f() {}\n".to_string(),
            ));
        }
    }
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let index = index_of(&borrowed);

    let view = index.view("layer:code-pkg").unwrap();
    let labels: Vec<&str> = view.nodes.iter().map(|n| n.label.as_str()).collect();
    // `pkg/` and `pkg/src/` hold nothing but one folder each, so they are skipped.
    assert_eq!(labels, vec!["alpha/", "beta/"]);
    assert_eq!(view.nodes[0].weight, 30);

    let inner = index.view(view.nodes[0].opens.as_deref().unwrap()).unwrap();
    assert_eq!(inner.nodes.len(), 30);
    assert_eq!(inner.nodes[0].label, "f00.ts");

    let detail = index.node_detail("pkg/src/beta/f07.ts").unwrap();
    assert_eq!(detail.home_view, "layer:code-pkg|pkg/src/beta/");

    // The way back up names every view that was opened on the way down.
    let steps = |id: &str| -> Vec<(String, String)> {
        let view = index.view(id).unwrap();
        view.breadcrumb
            .into_iter()
            .map(|c| (c.id, c.label))
            .collect()
    };
    let pair = |id: &str, label: &str| (id.to_string(), label.to_string());
    let folder = vec![
        pair(ROOT_VIEW, "Project"),
        pair("layer:code-pkg", "pkg/"),
        pair("layer:code-pkg|pkg/src/beta/", "beta/"),
    ];
    assert_eq!(steps("layer:code-pkg|pkg/src/beta/"), folder);
    let mut file = folder;
    file.push(pair("pkg/src/beta/f07.ts", "f07.ts"));
    assert_eq!(steps("pkg/src/beta/f07.ts"), file);
}

#[test]
fn details_and_search() {
    let index = index_of(PROJECT);
    let detail = index.node_detail("src/utils/format.ts#format").unwrap();
    assert_eq!(detail.home_view, "src/utils/format.ts");
    assert_eq!(detail.layer.as_deref(), Some("Library"));
    let uses: Vec<&str> = detail.uses.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(uses, vec!["pad"]);
    let used_by: Vec<&str> = detail.used_by.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(used_by, vec!["Button"]);

    let hits = index.search("but", 10);
    assert_eq!(hits[0].name, "Button");
    assert!(index.search("zzz", 10).is_empty());
    // A typing mistake still finds the name: letters in order, a wrong
    // letter, two swapped letters.
    assert_eq!(index.search("bttn", 10)[0].name, "Button");
    assert_eq!(index.search("buttin", 10)[0].name, "Button");
    assert_eq!(index.search("buttno", 10)[0].name, "Button");
    // A name that starts with the typed word stays before a name that is
    // only close to it.
    let names: Vec<String> = index
        .search("form", 10)
        .into_iter()
        .map(|hit| hit.name)
        .collect();
    assert_eq!(names.first().map(String::as_str), Some("format"));
    assert!(index.has_file("README.md"));
    assert!(!index.has_file("../etc/passwd"));
}

#[test]
fn a_box_and_its_panel_count_the_same_users_and_leave_tests_out() {
    let mut project = PROJECT.to_vec();
    project.push((
        "tests/format.test.ts",
        "import { format } from \"../src/utils/format\";\ntest(\"f\", () => format(1));\n",
    ));
    let index = index_of(&project);
    for id in ["src/utils/format.ts", "src/components/Button.tsx"] {
        let view = index.view(&index.home_view_of(index.by_id[id])).unwrap();
        let shown = view.nodes.iter().find(|n| n.id == id).unwrap().users;
        let detail = index.node_detail(id).unwrap();
        let mut listed: Vec<&str> = detail
            .used_by
            .iter()
            .filter(|n| n.edge_kind != "tested_by" && (!n.test || detail.test))
            .map(|n| n.id.as_str())
            .collect();
        listed.sort_unstable();
        listed.dedup();
        assert_eq!(shown, listed.len(), "{id}: box and panel agree");
    }
    // format.ts is used by Button.tsx; the test that imports it is not counted.
    let format = index.by_id["src/utils/format.ts"];
    assert_eq!(index.users[format], 1);
    let detail = index.node_detail("src/utils/format.ts").unwrap();
    assert!(detail
        .used_by
        .iter()
        .any(|n| n.id == "tests/format.test.ts" && n.test));
}

/// A project shaped like many real ones: one folder with nearly all the
/// code, and a few small things beside it.
fn mostly_src() -> GraphIndex {
    let mut sources: Vec<(String, String)> = Vec::new();
    for folder in ["alpha", "beta", "gamma"] {
        for n in 0..20 {
            sources.push((
                format!("src/{folder}/f{n:02}.ts"),
                "export function f() {}\n".to_string(),
            ));
        }
    }
    sources.push((
        "site/install.js".to_string(),
        "export function i() {}\n".to_string(),
    ));
    sources.push(("check.sh".to_string(), "echo ok\n".to_string()));
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    index_in_one_part(&borrowed)
}

#[test]
fn a_level_where_one_folder_holds_nearly_everything_is_skipped() {
    let index = mostly_src();
    let view = index.view("layer:library").unwrap();
    let labels: Vec<&str> = view.nodes.iter().map(|n| n.label.as_str()).collect();
    // `src/` is shown in place; `site/` stays beside its folders.
    assert!(
        labels.contains(&"alpha/") && labels.contains(&"site/"),
        "{labels:?}"
    );
    assert!(!labels.contains(&"src/"), "{labels:?}");
    assert!(view.description.unwrap().contains("inside src/"));

    // The way back up does not name the skipped folder either.
    let detail = index.node_detail("src/beta/f07.ts").unwrap();
    assert_eq!(detail.home_view, "layer:library|src/beta/");
    let crumbs: Vec<String> = index
        .view(&detail.home_view)
        .unwrap()
        .breadcrumb
        .into_iter()
        .map(|c| c.label)
        .collect();
    assert_eq!(crumbs, vec!["Project", "Library", "beta/"]);
    // An address typed by hand still works.
    assert!(index.view("layer:library|src/").is_some());
}

#[test]
fn an_even_split_is_not_skipped() {
    let mut sources: Vec<(String, String)> = Vec::new();
    for folder in ["web", "server"] {
        for n in 0..25 {
            sources.push((
                format!("{folder}/f{n:02}.ts"),
                "export function f() {}\n".to_string(),
            ));
        }
    }
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let index = index_in_one_part(&borrowed);
    let view = index.view("layer:library").unwrap();
    let labels: Vec<&str> = view.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, vec!["server/", "web/"]);
}

/// 26 files in one folder: a program and three sets of files that use
/// each other in a ring.
fn three_sets() -> GraphIndex {
    let mut sources: Vec<(String, String)> = vec![(
        "src/main.ts".to_string(),
        "import { a0 } from \"./a0\";\nimport { b0 } from \"./b0\";\nimport { c0 } from \"./c0\";\nexport function main() { a0(); b0(); c0(); }\n"
            .to_string(),
    )];
    for (set, size) in [("a", 10), ("b", 10), ("c", 5)] {
        for n in 0..size {
            let next = (n + 1) % size;
            sources.push((
                format!("src/{set}{n}.ts"),
                format!("import {{ {set}{next} }} from \"./{set}{next}\";\nexport function {set}{n}() {{ {set}{next}(); }}\n"),
            ));
        }
    }
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    index_of(&borrowed)
}

#[test]
fn a_view_with_too_many_files_shows_groups_of_files_that_use_each_other() {
    let index = three_sets();
    let view = index.view("layer:code-src").unwrap();
    assert!(view.nodes.len() <= 12, "{} boxes", view.nodes.len());
    // The program's start keeps a box of its own.
    let main = view.nodes.iter().find(|n| n.id == "src/main.ts").unwrap();
    assert!(main.starts);
    // A group holds files of one ring only, and is named after one of them.
    let groups: Vec<_> = view.nodes.iter().filter(|n| n.kind == "group").collect();
    assert!(groups.len() >= 3);
    for group in &groups {
        let set = &group.members[0][4..5];
        assert!(
            group.members.iter().all(|m| &m[4..5] == set),
            "{:?}",
            group.members
        );
        assert!(group.label.starts_with(set), "{}", group.label);
        assert!(group.label.ends_with(&format!(" + {}", group.weight - 1)));
    }
    let c = groups[0];
    // Opening a group shows its files, and the way back names the group.
    let inner = index.view(c.opens.as_deref().unwrap()).unwrap();
    assert_eq!(inner.id, c.id);
    assert_eq!(inner.nodes.len(), c.weight);
    let crumbs: Vec<&str> = inner.breadcrumb.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(crumbs, vec!["Project", "src/", c.label.as_str()]);
    assert_eq!(index.node_detail(&c.members[0]).unwrap().home_view, c.id);

    // The same files give the same groups.
    let again = three_sets().view("layer:code-src").unwrap();
    assert_eq!(
        serde_json::to_string(&view.nodes).unwrap(),
        serde_json::to_string(&again.nodes).unwrap()
    );
}

#[test]
fn every_node_sits_where_its_home_view_says() {
    for index in [index_of(PROJECT), mostly_src(), three_sets()] {
        for (node, info) in index.nodes.iter().enumerate() {
            // Folders are drawn as views of their own, not as nodes.
            if info.kind == crate::model::NodeKind::Module {
                continue;
            }
            let home = index.home_view_of(node);
            let view = index.view(&home).unwrap();
            assert!(
                view.nodes.iter().any(|n| n.id == info.id),
                "{} is drawn in {home}",
                info.id
            );
            assert_eq!(
                index.box_in_view(&home, node).as_deref(),
                Some(info.id.as_str())
            );
            assert_eq!(view.breadcrumb.last().unwrap().id, view.id, "{home}");
        }
    }
}

/// Two programs, a chain of files, a test, and a file nothing uses.
const PROGRAMS: &[(&str, &str)] = &[
    (
        "src/main.ts",
        "import { open } from \"./session\";\nexport function main() { open(); }\n",
    ),
    (
        "src/session.ts",
        "import { add } from \"./transcript\";\nexport function open() { add(); }\n",
    ),
    (
        "src/transcript.ts",
        "import { color } from \"./theme\";\nexport function add() { color(); }\nexport class Entry {}\n",
    ),
    ("src/theme.ts", "export function color() {}\n"),
    ("src/unused.ts", "export function lonely() {}\n"),
    (
        "tools/cli.ts",
        "import { color } from \"../src/theme\";\ncolor();\n",
    ),
    (
        "tests/session.test.ts",
        "import { open } from \"../src/session\";\nopen();\n",
    ),
    ("README.md", "# Demo\n"),
];

/// A Python package that is run with `python -m shop`, and that has a
/// file named `main.py` deeper inside which uses more files.
const PYTHON_PACKAGE: &[(&str, &str)] = &[
    ("shop/__init__.py", ""),
    (
        "shop/__main__.py",
        "from shop.commands import run\n\nrun()\n",
    ),
    ("shop/commands.py", "def run():\n    pass\n"),
    (
        "shop/admin/views/main.py",
        "from shop.admin import forms\nfrom shop.admin import lists\nfrom shop.admin import filters\n\n\ndef changelist():\n    forms.build()\n    lists.build()\n    filters.build()\n",
    ),
    ("shop/admin/forms.py", "def build():\n    pass\n"),
    ("shop/admin/lists.py", "def build():\n    pass\n"),
    ("shop/admin/filters.py", "def build():\n    pass\n"),
];

#[test]
fn a_python_package_starts_in_its_dunder_main_file() {
    // `python -m shop` runs `shop/__main__.py`: that is a rule of the
    // language. A file that is only named `main.py` is a guess, however
    // many files it uses (issue #103: Django's admin view `main.py`).
    let index = index_of(PYTHON_PACKAGE);
    let entries: Vec<&str> = index
        .entry_files()
        .iter()
        .map(|&file| index.nodes[file].id.as_str())
        .collect();
    assert_eq!(entries.first(), Some(&"shop/__main__.py"), "{entries:?}");
    let steps = index.steps_from_start();
    assert_eq!(steps.get(&index.by_id["shop/__main__.py"]), Some(&0));
    assert_eq!(steps.get(&index.by_id["shop/commands.py"]), Some(&1));
}

#[test]
fn the_program_starts_in_files_that_nothing_else_uses() {
    let index = index_of(PROGRAMS);
    let entries: Vec<&str> = index
        .entry_files()
        .iter()
        .map(|&file| index.nodes[file].id.as_str())
        .collect();
    assert_eq!(entries, vec!["src/main.ts", "tools/cli.ts"]);
    // The box that holds a start says so, at every level.
    let root = index.view(ROOT_VIEW).unwrap();
    assert!(root.nodes.iter().any(|n| n.starts));
    let home = index.home_view_of(index.by_id["src/main.ts"]);
    let view = index.view(&home).unwrap();
    let starts: Vec<&str> = view
        .nodes
        .iter()
        .filter(|n| n.starts)
        .map(|n| n.id.as_str())
        .collect();
    assert!(starts.contains(&"src/main.ts"), "{starts:?}");
    assert!(!starts.contains(&"src/session.ts"));
}

#[test]
fn the_route_leads_from_the_start_to_a_file_or_a_function() {
    let index = index_of(PROGRAMS);
    let view = index.home_view_of(index.by_id["src/transcript.ts"]);
    let route = index.route("src/transcript.ts", &view).unwrap();
    assert_eq!(route.reason, "ok");
    let ids: Vec<&str> = route.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["src/main.ts", "src/session.ts", "src/transcript.ts"]
    );
    assert_eq!(route.steps[2].box_id.as_deref(), Some("src/transcript.ts"));

    // Down to a class inside the file.
    let route = index.route("src/transcript.ts#Entry", &view).unwrap();
    assert_eq!(route.steps.last().unwrap().id, "src/transcript.ts#Entry");
    assert_eq!(
        route.steps.last().unwrap().box_id.as_deref(),
        Some("src/transcript.ts")
    );

    // The way from the program's start comes before a shorter one from a
    // script in `tools/`, which uses theme.ts directly.
    let route = index.route("src/theme.ts", &view).unwrap();
    let ids: Vec<&str> = route.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "src/main.ts",
            "src/session.ts",
            "src/transcript.ts",
            "src/theme.ts"
        ]
    );

    assert_eq!(
        index.route("src/unused.ts", &view).unwrap().reason,
        "not_reached"
    );
    assert_eq!(
        index.route("tests/session.test.ts", &view).unwrap().reason,
        "test"
    );
    assert_eq!(index.route("README.md", &view).unwrap().reason, "not_code");
    assert!(index.route("no/such/file.ts", &view).is_none());
}

#[test]
fn a_view_shows_the_places_outside_it_that_it_is_linked_with() {
    let mut project = PROJECT.to_vec();
    project.push((
        "tests/format.test.ts",
        "import { format } from \"../src/utils/format\";\ntest(\"f\", () => format(1));\n",
    ));
    let index = index_of(&project);
    // Nothing is outside the whole project.
    assert!(index.view(ROOT_VIEW).unwrap().outside.is_empty());

    let view = index.view("src/utils/format.ts").unwrap();
    let top = view.nodes.iter().map(|n| n.y).fold(f64::INFINITY, f64::min);
    let place = |id: &str| {
        view.outside
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("{id} in {:?}", view.outside))
    };
    // Button.tsx (in the UI layer) and the tests use format.ts, so their
    // outside boxes point directly to the target file view + node id instead
    // of jumping back to `root`.
    let button = place("outside:layer:web-app");
    assert_eq!(button.kind, "outside");
    assert!(button.y < top);
    assert_eq!(button.goes_to.as_deref(), Some("layer:web-app"));
    assert_eq!(
        button.target_node.as_deref(),
        Some("src/components/Button.tsx")
    );
    let tests = place("outside:layer:test");
    assert_ne!(tests.goes_to.as_deref(), Some(ROOT_VIEW));
    assert_eq!(tests.target_node.as_deref(), Some("tests/format.test.ts"));
    // Every line joins a place outside to a box of the view.
    let inside: Vec<&str> = view.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(view
        .outside_edges
        .iter()
        .any(|e| e.src == button.id && inside.contains(&e.dst.as_str())));

    // Seen from Button.tsx, format.ts is used: the row below. Page.tsx,
    // in the same layer, uses Button.tsx: the row above, as a box of the
    // layer's view.
    let view = index.view("src/components/Button.tsx").unwrap();
    let top = view.nodes.iter().map(|n| n.y).fold(f64::INFINITY, f64::min);
    let bottom = view
        .nodes
        .iter()
        .map(|n| n.y)
        .fold(f64::NEG_INFINITY, f64::max);
    let find = |id: &str| {
        view.outside
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("{id} in {:?}", view.outside))
    };
    assert!(find("outside:layer:library").y > bottom);
    let page = find("outside:src/components/Page.tsx");
    assert!(page.y < top);
    assert_eq!(page.goes_to.as_deref(), Some("layer:web-app"));
}

#[test]
fn a_group_shows_the_name_an_ai_gave_it_until_its_files_change() {
    let mut index = three_sets();
    // The first entry is the part all the files are in; then the groups.
    let all = index.all_groups();
    assert_eq!(all[0].key, "part:code-src");
    let groups: Vec<_> = all.into_iter().skip(1).collect();
    assert!(groups.len() >= 3 && groups.iter().all(|group| !group.named));
    let named = &groups[0];
    index.group_names.insert(
        named.key.clone(),
        GroupName {
            name: "Ring of work".to_string(),
            about: Some("These files pass the work around in a circle.".to_string()),
        },
    );

    // The box, the view inside it and the way back all use the name.
    let view = index.view("layer:code-src").unwrap();
    let first = &index.nodes[named.files[0]].id;
    let node = view
        .nodes
        .iter()
        .find(|n| n.members.contains(first))
        .unwrap();
    assert_eq!(node.label, "Ring of work");
    assert!(node.named_by_ai);
    assert_eq!(
        node.description.as_deref(),
        Some("These files pass the work around in a circle.")
    );
    let inner = index.view(node.opens.as_deref().unwrap()).unwrap();
    assert_eq!(inner.title, "Ring of work");
    assert_eq!(inner.breadcrumb.last().unwrap().label, "Ring of work");
    assert!(index.all_groups()[1].named);
    // The other groups keep the names of their files.
    assert!(view
        .nodes
        .iter()
        .filter(|n| n.kind == "group" && n.id != node.id)
        .all(|n| !n.named_by_ai));

    // With one more file, it is another group, which has no name yet.
    let mut members = named.files.clone();
    members.push(index.by_id["src/main.ts"]);
    let bigger = FileGroup {
        anchor: members[0],
        members,
        loose: false,
    };
    assert_ne!(index.group_key(&bigger), named.key);
}

#[test]
fn the_first_page_says_what_the_project_is_and_where_each_program_starts() {
    let mut graph = graph_of(&[
        (
            "web/main.tsx",
            "import { App } from \"./App\";\nexport function start() { App(); }\n",
        ),
        ("web/App.tsx", "export function App() {}\n"),
        ("api/main.py", "from .routes import upload\napp = upload\n"),
        ("api/routes.py", "def upload():\n    pass\n"),
        // A deployment script uses the server's start. It is still its start.
        ("api/deploy.py", "from .main import app\n"),
        ("README.md", "# Demo\n"),
    ]);
    let manifest = |folder: &str, family: Family, deps: &[&str]| Manifest {
        folder: folder.to_string(),
        file: format!("{folder}manifest"),
        family,
        name: None,
        deps: deps.iter().map(|dep| dep.to_string()).collect(),
        program: false,
    };
    graph.manifests = vec![
        manifest("web/", Family::Js, &["react"]),
        manifest("api/", Family::Python, &["fastapi"]),
    ];
    graph
        .readmes
        .insert(String::new(), "A demo app that stores uploads.".to_string());
    let index = GraphIndex::new(graph);

    let page = index.overview();
    assert_eq!(
        page.about.as_deref(),
        Some("A demo app that stores uploads.")
    );
    assert_eq!(page.about_from.as_deref(), Some("README.md"));
    assert_eq!(
        page.summary,
        "It holds a web app made with React and a server made with FastAPI."
    );
    let parts: Vec<(&str, bool)> = page
        .parts
        .iter()
        .map(|part| (part.name.as_str(), part.program))
        .collect();
    assert_eq!(
        parts,
        [("Web app", true), ("Server", true), ("Docs", false)]
    );
    let starts: Vec<&str> = page.starts.iter().map(|start| start.id.as_str()).collect();
    assert_eq!(starts, ["web/main.tsx", "api/main.py"]);
    assert_eq!(page.starts[1].part, "Server");
    assert_eq!(page.files, page.code_files + page.other_files);
    assert_eq!(page.code_files, 5);
    assert_eq!(page.other_files, 1);
    assert!(page
        .parts
        .iter()
        .all(|p| p.files == p.code_files + p.other_files));
}

#[test]
fn file_panel_counts_align_with_symbol_level_arrows_and_adjacency_lists() {
    // Go files in the same package call each other without any import edge,
    // and a TS frontend calls a Rust axum endpoint via HTTP Requests.
    let mut graph = graph_of(&[
        (
            "web/api.ts",
            "export async function listScans() { return await fetch('/scans'); }\n",
        ),
        (
            "server/routes.rs",
            "fn router() { Router::new().route(\"/scans\", get(list_scans)); }\nasync fn list_scans() {}\n",
        ),
        (
            "goapp/main.go",
            "package main\nfunc main() { Helper() }\n",
        ),
        (
            "goapp/helper.go",
            "package main\nfunc Helper() {}\n",
        ),
    ]);
    graph.manifests = vec![
        Manifest {
            folder: "web/".to_string(),
            file: "web/package.json".to_string(),
            family: Family::Js,
            name: None,
            deps: vec!["react".to_string()],
            program: false,
        },
        Manifest {
            folder: "server/".to_string(),
            file: "server/Cargo.toml".to_string(),
            family: Family::Rust,
            name: None,
            deps: vec!["axum".to_string()],
            program: true,
        },
        Manifest {
            folder: "goapp/".to_string(),
            file: "goapp/go.mod".to_string(),
            family: Family::Go,
            name: Some("example.com/goapp".to_string()),
            deps: Vec::new(),
            program: true,
        },
    ];
    let index = GraphIndex::new(graph);

    // Adjacency lists cover every kept edge.
    let total_out: usize = index.out_edges.iter().map(Vec::len).sum();
    let total_in: usize = index.in_edges.iter().map(Vec::len).sum();
    assert_eq!(total_out, index.edge_count());
    assert_eq!(total_in, index.edge_count());

    // Rust server file is used by web/api.ts via symbol-level HTTP Requests.
    let server_detail = index.node_detail("server/routes.rs").unwrap();
    assert_eq!(server_detail.used_by.len(), 1);
    assert_eq!(server_detail.used_by[0].id, "web/api.ts");
    assert_eq!(server_detail.used_by[0].home_view, "layer:web-app");
    let server_view = index.view("layer:server").unwrap();
    let server_box = server_view
        .nodes
        .iter()
        .find(|n| n.id == "server/routes.rs")
        .unwrap();
    assert_eq!(server_box.users, 1);

    // Go same-package file `goapp/helper.go` is used by `goapp/main.go` with no import edge.
    let helper_detail = index.node_detail("goapp/helper.go").unwrap();
    assert_eq!(helper_detail.used_by.len(), 1);
    assert_eq!(helper_detail.used_by[0].id, "goapp/main.go");
    let main_detail = index.node_detail("goapp/main.go").unwrap();
    assert_eq!(main_detail.uses.len(), 1);
    assert_eq!(main_detail.uses[0].id, "goapp/helper.go");
}

#[test]
fn starts_here_is_unified_between_overview_and_map() {
    let index = index_of(PROGRAMS);
    let overview = index.overview();
    let overview_starts: std::collections::BTreeSet<&str> =
        overview.starts.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        overview_starts,
        std::collections::BTreeSet::from(["src/main.ts"])
    );
    // Scripts part (`tools/cli.ts`) is not listed as a program start in overview,
    // so the map must not badge `layer:scripts` or `tools/cli.ts` as "Starts here".
    let root = index.view(ROOT_VIEW).unwrap();
    let scripts_box = root.nodes.iter().find(|n| n.id == "layer:scripts").unwrap();
    assert!(!scripts_box.starts);
    let scripts_view = index.view("layer:scripts").unwrap();
    assert!(scripts_view.nodes.iter().all(|n| !n.starts));
}

/// Each view looks only at the links of its own nodes. That gives the
/// same views as looking at every link of the map, for every view of
/// every fixture.
#[test]
fn every_view_is_the_same_as_when_it_read_every_link() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut views = 0;
    for entry in std::fs::read_dir(&fixtures).unwrap() {
        let root = entry.unwrap().path();
        if !root.is_dir() {
            continue;
        }
        let db = std::env::temp_dir().join(format!(
            "und-views-{}-{}.db",
            root.file_name().unwrap().to_string_lossy(),
            std::process::id()
        ));
        let report = crate::scan(&crate::ScanOptions {
            root: root.clone(),
            db_path: Some(db.clone()),
            force: true,
        })
        .unwrap();
        let graph = crate::store::Store::open(&report.db_path)
            .unwrap()
            .load_graph()
            .unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        let index = GraphIndex::new(graph);
        for (id, view) in index.all_views() {
            let before = index.view_reading_every_link(&id).unwrap();
            assert_eq!(
                serde_json::to_value(&view).unwrap(),
                serde_json::to_value(&before).unwrap(),
                "{}: {id}",
                root.display()
            );
            views += 1;
        }
    }
    assert!(views > 100, "{views} views");
}
