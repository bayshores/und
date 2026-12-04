//! Option 3 (#315): when a project folder, its `.und` folder or its map file
//! is read-only (Cases A-D), `und` stores the map in its private cache folder
//! (`<cache>/und/maps/<hash>/graph.db`), tells the user once on stderr, and
//! turns off pins and the agent trail plainly. When the cache folder itself
//! cannot be written either, `und` falls back to one plain sentence naming
//! what is read-only and `--db`.

use std::fs;
use std::path::{Path, PathBuf};

use und_core::trust::CACHED_MAP_NOTICE;
#[cfg(unix)]
use und_core::trust::{PINS_OFF_READ_ONLY, TRAIL_OFF_READ_ONLY};

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn restore_writable_tree(root: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = fs::symlink_metadata(root) else {
            return;
        };
        if meta.file_type().is_symlink() {
            return;
        }
        if meta.is_dir() {
            let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o755));
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    restore_writable_tree(&entry.path());
                }
            }
        } else {
            let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o644));
        }
    }
    #[cfg(not(unix))]
    let _ = root;
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("und-cli-ro-{name}-{}", std::process::id()));
        restore_writable_tree(&path);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        restore_writable_tree(&self.path);
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn writable_project_keeps_map_in_project_und_with_no_cache_notice() {
    let dir = TempDir::new("writable");
    let root = dir.path().join("project");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&cache).unwrap();
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &root,
    );

    let output = crate::common::und_program()
        .args(["scan", "."])
        .current_dir(&root)
        .env("UND_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(root.join(".und/graph.db").is_file());
    assert!(!cache.join("und/maps").exists());
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains(CACHED_MAP_NOTICE),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn read_only_projects_use_private_cache_across_cases_a_to_d() {
    use std::io::Write;
    use std::process::Stdio;

    for case in [
        "case-a-map-file",
        "case-b-und-folder",
        "case-c-whole-project-with-map",
        "case-d-whole-project-no-und",
    ] {
        let dir = TempDir::new(case);
        let root = dir.path().join("project");
        let cache = dir.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        copy_folder(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
            &root,
        );

        let und = |args: &[&str]| {
            crate::common::und_program()
                .args(args)
                .current_dir(&root)
                .env("UND_CACHE_DIR", &cache)
                .output()
                .unwrap()
        };

        let db = root.join(".und/graph.db");
        let und_dir = root.join(".und");

        if case != "case-d-whole-project-no-und" {
            assert!(und(&["scan", "."]).status.success(), "{case}: initial scan");
        }

        match case {
            "case-a-map-file" => {
                set_mode(&db, 0o444);
            }
            "case-b-und-folder" => {
                set_mode(&und_dir, 0o555);
            }
            "case-c-whole-project-with-map" => {
                set_mode(&db, 0o444);
                set_mode(&und_dir, 0o555);
                set_mode(&root, 0o555);
            }
            "case-d-whole-project-no-und" => {
                set_mode(&root, 0o555);
            }
            _ => unreachable!(),
        }

        // 1. First `und scan` falls back to cache and prints the one-time notice on stderr.
        let scanned = und(&["scan", "."]);
        assert!(
            scanned.status.success(),
            "{case}: scan failed: {}",
            String::from_utf8_lossy(&scanned.stderr)
        );
        let scan_stdout = String::from_utf8_lossy(&scanned.stdout);
        let scan_stderr = String::from_utf8_lossy(&scanned.stderr);
        assert!(
            scan_stdout.contains(&cache.join("und/maps").display().to_string()),
            "{case}: stdout should name cache db, got:\n{scan_stdout}"
        );
        assert!(
            scan_stderr.contains(CACHED_MAP_NOTICE),
            "{case}: first command should print cache notice on stderr, got:\n{scan_stderr}"
        );

        // 2. `und query` reads from the cached map without repeating the notice.
        let queried = und(&["query", "def", "createScan", "--path", "."]);
        assert!(
            queried.status.success(),
            "{case}: query failed: {}",
            String::from_utf8_lossy(&queried.stderr)
        );
        let query_stdout = String::from_utf8_lossy(&queried.stdout);
        let query_stderr = String::from_utf8_lossy(&queried.stderr);
        assert!(
            query_stdout.contains("createScan"),
            "{case}: query stdout:\n{query_stdout}"
        );
        assert!(
            !query_stderr.contains(CACHED_MAP_NOTICE),
            "{case}: notice must not repeat on query:\n{query_stderr}"
        );

        // 3. `und tour` and `und pack` work seamlessly with no repeated notice.
        let tour = und(&["tour", "."]);
        assert!(
            tour.status.success(),
            "{case}: tour failed: {}",
            String::from_utf8_lossy(&tour.stderr)
        );
        assert!(!String::from_utf8_lossy(&tour.stderr).contains(CACHED_MAP_NOTICE));

        let pack = und(&["pack", "create scan", "--path", "."]);
        assert!(
            pack.status.success(),
            "{case}: pack failed: {}",
            String::from_utf8_lossy(&pack.stderr)
        );

        // 4. `und export --format svg --out <elsewhere>` works.
        let svg_out = dir.path().join("map.svg");
        let exported = und(&[
            "export",
            "--format",
            "svg",
            "--out",
            svg_out.to_str().unwrap(),
            ".",
        ]);
        assert!(
            exported.status.success(),
            "{case}: export failed: {}",
            String::from_utf8_lossy(&exported.stderr)
        );
        assert!(svg_out.is_file(), "{case}: svg written");

        // 5. Pins are turned off plainly and never write into the project.
        let pin_list = und(&["pin", "list", "--path", "."]);
        assert!(pin_list.status.success(), "{case}: pin list");
        assert!(
            String::from_utf8_lossy(&pin_list.stdout).contains(PINS_OFF_READ_ONLY),
            "{case}: pin list stdout: {}",
            String::from_utf8_lossy(&pin_list.stdout)
        );

        let pin_add = und(&["pin", "add", "web/src/api.ts", "--path", "."]);
        assert!(!pin_add.status.success(), "{case}: pin add must fail");
        assert_eq!(
            String::from_utf8_lossy(&pin_add.stderr),
            format!("error: {PINS_OFF_READ_ONLY}\n"),
            "{case}"
        );

        let pin_rm = und(&["pin", "remove", "web/src/api.ts", "--path", "."]);
        assert!(!pin_rm.status.success(), "{case}: pin remove must fail");
        assert_eq!(
            String::from_utf8_lossy(&pin_rm.stderr),
            format!("error: {PINS_OFF_READ_ONLY}\n"),
            "{case}"
        );

        // 6. Agent trail is turned off plainly and hooks exit cleanly without writing.
        let trail_show = und(&["trail", "show", "--path", "."]);
        assert!(trail_show.status.success(), "{case}: trail show");
        assert!(
            String::from_utf8_lossy(&trail_show.stdout).contains(TRAIL_OFF_READ_ONLY),
            "{case}: trail show stdout: {}",
            String::from_utf8_lossy(&trail_show.stdout)
        );

        let trail_clear = und(&["trail", "clear", "--path", "."]);
        assert!(!trail_clear.status.success(), "{case}: trail clear");
        assert_eq!(
            String::from_utf8_lossy(&trail_clear.stderr),
            format!("error: {TRAIL_OFF_READ_ONLY}\n"),
            "{case}"
        );

        let mut record_child = crate::common::und_program()
            .args(["trail", "record", "--path", "."])
            .current_dir(&root)
            .env("UND_CACHE_DIR", &cache)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let hook = serde_json::json!({
            "session_id": "s1",
            "hook_event_name": "PostToolUse",
            "cwd": root,
            "tool_name": "Read",
            "tool_input": { "file_path": root.join("web/src/api.ts") },
        })
        .to_string();
        record_child
            .stdin
            .take()
            .unwrap()
            .write_all(hook.as_bytes())
            .unwrap();
        let record_out = record_child.wait_with_output().unwrap();
        assert!(record_out.status.success(), "{case}: trail record hook");

        // 7. Explicit `--db <elsewhere>` still writes directly there with no cache notice.
        let elsewhere = dir.path().join("explicit.db");
        let with_db = und(&["scan", ".", "--db", elsewhere.to_str().unwrap()]);
        assert!(with_db.status.success(), "{case}: --db scan");
        assert!(elsewhere.is_file(), "{case}: --db file created");
        assert!(!String::from_utf8_lossy(&with_db.stderr).contains(CACHED_MAP_NOTICE));

        if case == "case-d-whole-project-no-und" {
            assert!(!und_dir.exists(), "{case}: .und must not exist");
        }
    }
}

#[cfg(unix)]
#[test]
fn unwritable_cache_keeps_plain_read_only_sentence() {
    let tail = "is read-only, and und needs to write the project's map in its .und folder. on the command line, `--db <path>` keeps the map somewhere else, like `und scan --db ~/und-maps/project.db`";
    for case in ["map-file", "und-folder", "project-folder"] {
        let dir = TempDir::new(&format!("fallback-err-{case}"));
        let root = dir.path().join("project");
        let setup_cache = dir.path().join("setup-cache");
        let ro_cache = dir.path().join("ro-cache");
        fs::create_dir_all(&setup_cache).unwrap();
        fs::create_dir_all(&ro_cache).unwrap();
        copy_folder(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
            &root,
        );
        let und_with_cache = |args: &[&str], cache_dir: &Path| {
            crate::common::und_program()
                .args(args)
                .current_dir(&root)
                .env("UND_CACHE_DIR", cache_dir)
                .output()
                .unwrap()
        };
        let db = root.join(".und/graph.db");
        let (locked, what) = match case {
            "map-file" => {
                assert!(und_with_cache(&["scan", "."], &setup_cache)
                    .status
                    .success());
                (db.clone(), format!("the map file {}", db.display()))
            }
            "und-folder" => {
                assert!(und_with_cache(&["scan", "."], &setup_cache)
                    .status
                    .success());
                let und_dir = root.join(".und");
                (
                    und_dir.clone(),
                    format!("the .und folder {}", und_dir.display()),
                )
            }
            _ => (
                root.clone(),
                format!("the project folder {}", root.display()),
            ),
        };
        set_mode(&ro_cache, 0o555);
        set_mode(&locked, if locked.is_dir() { 0o555 } else { 0o444 });
        let output = und_with_cache(&["tour", root.to_str().unwrap()], &ro_cache);
        let elsewhere = dir.path().join("elsewhere.db");
        let with_db = und_with_cache(
            &[
                "scan",
                root.to_str().unwrap(),
                "--db",
                elsewhere.to_str().unwrap(),
            ],
            &ro_cache,
        );
        assert!(!output.status.success(), "{case}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("error: {what} {tail}\n"),
            "{case}"
        );
        assert!(with_db.status.success(), "{case}");
    }
}
