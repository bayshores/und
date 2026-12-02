//! A web app and the server it talks to (`fixtures/webapp`): the map must
//! show them as two programs, and link each request of the app to the
//! server code that answers it.

use std::path::PathBuf;

use und_core::lang::is_test_path;
use und_core::layout_stack::build_stack;
use und_core::model::{EdgeKind, NodeKind};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::voice::Voice;
use und_core::{scan, ScanOptions};

#[test]
fn a_web_app_s_requests_lead_to_the_server_code_that_answers_them() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
    let db_path = std::env::temp_dir().join(format!("und-webapp-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root,
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let graph = Store::open(&report.db_path).unwrap().load_graph().unwrap();
    let _ = std::fs::remove_file(&db_path);

    for path in ["backend/tests/test_main.py", "src/api.test.ts"] {
        assert!(is_test_path(path), "{path}");
    }

    let mut requests: Vec<(String, String)> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Requests)
        .map(|edge| (edge.src.clone(), edge.dst.clone()))
        .collect();
    requests.sort();
    let pair = |from: &str, to: &str| {
        (
            format!("src/api.ts#{from}"),
            format!("backend/app/api/scans.py#{to}"),
        )
    };
    // `await postJson<T>("/scans")` is POST /scans under the router's
    // prefix; a template with the server's address in front still counts;
    // GET /scans is not POST /scans.
    assert_eq!(
        requests,
        [
            pair("createScan", "create_scan"),
            pair("getScan", "get_scan"),
            pair("listScans", "list_scans"),
            pair("uploadVideo", "upload_video"),
        ]
    );

    let index = GraphIndex::new(graph);
    let page = index.overview();
    assert_eq!(
        page.summary,
        "It holds a web app made with React and a server made with FastAPI."
    );
    // The way from the app's start reaches the server's code.
    let route = index
        .route("backend/app/api/scans.py#upload_video", "root")
        .unwrap();
    let names: Vec<&str> = route.steps.iter().map(|step| step.name.as_str()).collect();
    assert_eq!(
        names,
        ["main.tsx", "api.ts", "scans.py", "upload_video"],
        "{route:?}"
    );

    // The tour tells it as a story, and its end says it in one paragraph.
    let tour = index.generated_tour();
    let titles: Vec<&str> = tour.steps.iter().map(|step| step.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "What this project is",
            "Its parts",
            "Where it starts",
            "From the web app to the server",
            "How it is checked",
        ],
        "{tour:#?}"
    );
    // The first three are whole pages before the map.
    let pages: Vec<Option<&str>> = tour.steps.iter().map(|step| step.page.as_deref()).collect();
    assert_eq!(
        pages,
        [Some("about"), Some("parts"), Some("starts"), None, None]
    );
    assert!(
        tour.steps[2].text.starts_with(
            "The web app starts in `src/main.tsx`. The server starts in `backend/app/main.py`."
        ),
        "{}",
        tour.steps[2].text
    );
    let story = &tour.steps[3];
    assert_eq!(
        story.node.as_deref(),
        Some("backend/app/api/scans.py#create_scan")
    );
    assert_eq!(story.view, "root");

    let tests = tour.steps.last().unwrap();
    assert_eq!(tests.view, "layer:test");
    assert_eq!(tests.node, None);
    assert_eq!(
        tests.text,
        "2 test files check the code. A test is code that runs other code and checks the result. \
         They are in 2 folders: `backend/` checks the server (1 file) and `src/` checks the web app (1 file). \
         Zoom into a folder to see its tests."
    );
    let view = index.view(&tests.view).unwrap();
    let folders: Vec<_> = view
        .nodes
        .iter()
        .map(|node| {
            (
                node.label.as_str(),
                node.kind.as_str(),
                node.weight,
                node.description.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        folders,
        [
            ("backend/", "folder", 1, Some("Checks the server.")),
            ("src/", "folder", 1, Some("Checks the web app.")),
        ]
    );
    assert_eq!(
        index
            .view("root")
            .unwrap()
            .nodes
            .iter()
            .find(|node| node.id == tests.view)
            .unwrap()
            .weight,
        folders.iter().map(|folder| folder.2).sum::<usize>()
    );
    assert!(
        tour.explain
            .starts_with("A small web app that uploads videos of scans to its server"),
        "{}",
        tour.explain
    );
    assert!(
        tour.explain.contains(
            "When someone uses the web app, createScan in api.ts sends a request to the server, and create_scan in scans.py answers it."
        ),
        "{}",
        tour.explain
    );
    assert!(tour.explain.ends_with("2 test files check it."));
}

/// The scan report and the overview count the same code files. The
/// sample has `index.html`: code on the map whose structure und does not
/// read yet, so it is not in the scan's list of files that were read.
#[test]
fn the_scan_report_and_the_overview_count_the_same_code_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
    let db_path = std::env::temp_dir().join(format!("und-webapp-count-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root,
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let graph = Store::open(&report.db_path).unwrap().load_graph().unwrap();
    let _ = std::fs::remove_file(&db_path);

    assert!(report.files.iter().all(|file| file.path != "index.html"));
    let overview = GraphIndex::new(graph).overview();
    assert_eq!(report.code_files, overview.code_files);
    assert_eq!(report.code_files, report.files.len() + 1);
}

/// The Story and the Map's panel count the files of a project in two
/// ways. Both ways must add up to the number of files that were read.
#[test]
fn the_counts_of_files_add_up_to_the_files_that_were_read() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
    let db_path = std::env::temp_dir().join(format!("und-counts-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root,
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let graph = Store::open(&report.db_path).unwrap().load_graph().unwrap();
    let _ = std::fs::remove_file(&db_path);
    let index = GraphIndex::new(graph);

    // The Story: code files and other files.
    let page = index.overview();
    assert_eq!(report.files_total, 13);
    assert_eq!(page.code_files + page.other_files, report.files_total);
    assert_eq!(page.files, report.files_total);
    assert_eq!(
        page.files_line(),
        "13 files in all, 10 of them code and 3 documents or settings"
    );
    // Each part is counted the same way, and no file is in two parts.
    for part in &page.parts {
        assert_eq!(part.code_files + part.other_files, part.files, "{part:?}");
    }
    let in_parts: usize = page.parts.iter().map(|part| part.files).sum();
    assert_eq!(in_parts, report.files_total);

    // The Map: the files of the building, and the tests, documents and
    // settings it leaves out.
    let scene = build_stack(&index, None, 800);
    assert_eq!(scene.files + scene.left_out, report.files_total);
    assert_eq!(scene.files_title(), "8 files");
    // "13 files" is what the Story's line starts with too.
    assert_eq!(
        scene.left_out_note().as_deref(),
        Some("the other 5 of the 13 files are tests, documents and settings")
    );
    // With folders as blocks, the numbers stay the same.
    let folders = build_stack(&index, None, 3);
    assert!(folders.grouped);
    assert_eq!(folders.files + folders.left_out, report.files_total);
    // The building of one part says only how many files it shows.
    let part = index
        .parts()
        .iter()
        .find(|part| part.name == "Server")
        .unwrap();
    let server = build_stack(&index, Some(&part.id), 800);
    assert_eq!(server.left_out, 0);
    assert_eq!(server.files_title(), "4 files");
    assert_eq!(server.left_out_note(), None);
}

/// The desktop app tells the same story in its own voice: lowercase, no
/// period at the end, and words for the picture it shows (blocks and
/// lines, no numbered boxes, no dashed line).
#[test]
fn the_app_s_story_is_worded_as_a_person_would_say_it() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
    let db_path = std::env::temp_dir().join(format!("und-webapp-spoken-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root,
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let graph = Store::open(&report.db_path).unwrap().load_graph().unwrap();
    let _ = std::fs::remove_file(&db_path);
    let index = GraphIndex::new(graph);
    let tour = index.tour_in(None, Voice::Spoken);
    let written = index.tour(None);
    let titles = |tour: &und_core::tour::Tour| -> Vec<String> {
        tour.steps.iter().map(|step| step.title.clone()).collect()
    };
    assert_eq!(titles(&tour), titles(&written), "the titles are the same");
    let texts: Vec<&str> = tour.steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(
        texts[..4],
        [
            "A small web app that uploads videos of scans to its server, which stores them and lists them again. it has a web app made with React and a server made with FastAPI",
            "in `src/` there's the web app, the screens people use in a web browser, made with React. in `backend/` there's the server, the code on a server that answers the apps, made with FastAPI. next to them are tests (2 files), settings (2 files) and docs (1 file). a line from one block to another means the first uses the second",
            "the web app starts in `src/main.tsx`. the server starts in `backend/app/main.py`. a start is the best first file to read, everything else runs from there",
            "`main.tsx` starts the web app and leads to `api.ts`. there `createScan` sends a request to the server, and `create_scan` in `scans.py` answers it",
        ]
    );
    for text in &texts {
        assert!(!text.ends_with('.'), "{text}");
        assert!(!text.contains("box"), "{text}");
    }
    assert!(tour.explain.starts_with("A small web app"));
    assert!(tour.explain.contains(". the web app starts in src/main.tsx and the server in backend/app/main.py. when someone uses the web app"));
    assert!(!tour.explain.ends_with('.'));
}

/// The server keeps its scans in `SCANS`, a dictionary at the top of
/// `scans.py`. The map knows which functions change it and which only
/// read it, but no view, tour or count shows it yet.
#[test]
fn the_server_s_store_of_scans_is_data_with_its_readers_and_writers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
    let db_path = std::env::temp_dir().join(format!("und-webapp-data-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root,
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let graph = Store::open(&report.db_path).unwrap().load_graph().unwrap();
    let _ = std::fs::remove_file(&db_path);

    let scans = "backend/app/api/scans.py#SCANS";
    let data: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Data)
        .map(|node| node.id.as_str())
        .collect();
    assert_eq!(data, [scans]);

    let mut links: Vec<(&str, &str)> = graph
        .edges
        .iter()
        .filter(|edge| edge.dst == scans && edge.kind != EdgeKind::Contains)
        .map(|edge| {
            let function = edge.src.rsplit('#').next().unwrap();
            (function, edge.kind.as_str())
        })
        .collect();
    links.sort();
    assert_eq!(
        links,
        [
            ("create_scan", "reads"),
            ("create_scan", "writes"),
            ("get_scan", "reads"),
            ("list_scans", "reads"),
            ("upload_video", "writes"),
        ]
    );

    let index = GraphIndex::new(graph);
    assert!(
        index.nodes().iter().all(|node| node.kind != NodeKind::Data),
        "the views do not show data yet"
    );
    assert!(index
        .edges()
        .iter()
        .all(|edge| !matches!(edge.kind, EdgeKind::Reads | EdgeKind::Writes)));
    assert_eq!(index.data_nodes().len(), 1);
    assert_eq!(index.data_edges().len(), 5);

    // `und query about SCANS` reads this.
    let detail = index.node_detail(scans).unwrap();
    assert_eq!(detail.node.kind, NodeKind::Data);
    assert_eq!(
        detail.node.signature.as_deref(),
        Some("SCANS: dict[str, bytes] = {}")
    );
    assert_eq!(detail.layer.as_deref(), Some("Server"));
    let used_by: Vec<(&str, &str)> = detail
        .used_by
        .iter()
        .map(|link| (link.name.as_str(), link.edge_kind))
        .collect();
    assert_eq!(
        used_by,
        [
            ("create_scan", "reads"),
            ("create_scan", "writes"),
            ("get_scan", "reads"),
            ("list_scans", "reads"),
            ("upload_video", "writes"),
        ]
    );
}
