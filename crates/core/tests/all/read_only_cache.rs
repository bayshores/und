//! Option 3 (#315): when a project's `.und` folder or map file is read-only
//! (Cases A-D), `und` stores the map in its private cache folder
//! (`<cache>/und/maps/<hash>/graph.db`), tells the user once, and turns off
//! pins and the agent trail for that project without writing into it.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use und_core::pins::Pins;
#[cfg(unix)]
use und_core::store::DATA_DIR;
use und_core::store::{MapLocation, Store};
use und_core::trail::Trail;
#[cfg(unix)]
use und_core::trust::{LinkedMap, PinsOffReadOnly, ReadOnlyMap, PINS_OFF_READ_ONLY};
#[cfg(unix)]
use und_core::und_folder::cache_map_path_for;
use und_core::und_folder::project_is_read_only;
use und_core::work_lock::CACHE_DIR_ENV;
use und_core::{scan, ScanOptions};

static CACHE_ENV_LOCK: Mutex<()> = Mutex::new(());

struct CacheEnvGuard {
    _lock: MutexGuard<'static, ()>,
    prev: Option<OsString>,
    dir: PathBuf,
}

impl CacheEnvGuard {
    fn new(name: &str) -> Self {
        Self::create(name, false)
    }

    #[cfg(unix)]
    fn new_read_only(name: &str) -> Self {
        Self::create(name, true)
    }

    fn create(name: &str, read_only: bool) -> Self {
        let lock = CACHE_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("und-core-ro-cache-{name}-{}", std::process::id()));
        restore_writable_tree(&dir);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        if read_only {
            set_mode(&dir, 0o555);
        }
        #[cfg(not(unix))]
        let _ = read_only;
        let prev = std::env::var_os(CACHE_DIR_ENV);
        std::env::set_var(CACHE_DIR_ENV, &dir);
        Self {
            _lock: lock,
            prev,
            dir,
        }
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for CacheEnvGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(val) => std::env::set_var(CACHE_DIR_ENV, val),
            None => std::env::remove_var(CACHE_DIR_ENV),
        }
        restore_writable_tree(&self.dir);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("und-core-ro-proj-{name}-{}", std::process::id()));
        restore_writable_tree(&root);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/math.ts"),
            "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
        )
        .unwrap();
        fs::write(
            root.join("src/app.ts"),
            "import { add } from './math';\nexport function total() {\n  return add(1, 2);\n}\n",
        )
        .unwrap();
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        restore_writable_tree(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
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

#[test]
fn writable_project_stays_in_project_und_folder() {
    let cache = CacheEnvGuard::new("writable");
    let project = TempProject::new("writable");

    let report = scan(&ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap();
    assert!(!report.is_in_cache());
    assert_eq!(report.map_location, MapLocation::InProject);
    assert_eq!(
        report.db_path,
        Store::default_path(&project.path().canonicalize().unwrap())
    );
    assert!(
        !cache.path().join("und/maps").exists(),
        "writable projects must not create a cached map"
    );

    let store = Store::open(&report.db_path).unwrap();
    assert!(!store.is_in_cache());
    assert_eq!(store.map_location(), MapLocation::InProject);
    assert!(!store.take_cache_notice().unwrap());
    assert!(!project_is_read_only(project.path()).unwrap());

    let mut pins = Pins::default();
    pins.add("src/math.ts");
    pins.save(project.path()).unwrap();
    assert_eq!(Pins::load(project.path()).unwrap().list(), ["src/math.ts"]);
    assert!(Trail::of_project(project.path()).unwrap().is_some());
}

#[cfg(unix)]
#[test]
fn cases_a_to_d_fall_back_to_private_cache_and_leave_project_untouched() {
    use std::os::unix::fs::PermissionsExt;

    for case in [
        "case-a-ro-db",
        "case-b-ro-und",
        "case-c-ro-all-with-map",
        "case-d-ro-all-no-und",
    ] {
        let cache = CacheEnvGuard::new(case);
        let project = TempProject::new(case);
        let root = project.path();
        let und_dir = root.join(DATA_DIR);
        let project_db = Store::default_path(root);

        if case != "case-d-ro-all-no-und" {
            let initial = scan(&ScanOptions {
                root: root.to_path_buf(),
                db_path: None,
                force: false,
            })
            .unwrap();
            assert!(!initial.is_in_cache(), "{case}");
        }

        let db_bytes_before = fs::read(&project_db).ok();

        match case {
            "case-a-ro-db" => {
                set_mode(&project_db, 0o444);
            }
            "case-b-ro-und" => {
                set_mode(&und_dir, 0o555);
            }
            "case-c-ro-all-with-map" => {
                set_mode(&project_db, 0o444);
                set_mode(&und_dir, 0o555);
                set_mode(root, 0o555);
            }
            "case-d-ro-all-no-und" => {
                set_mode(root, 0o555);
            }
            _ => unreachable!(),
        }

        assert!(project_is_read_only(root).unwrap(), "{case}");

        let report = scan(&ScanOptions {
            root: root.to_path_buf(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert!(report.is_in_cache(), "{case}");
        assert_eq!(
            report.map_location,
            MapLocation::InCache(report.db_path.clone()),
            "{case}"
        );
        let expected_cache_db = cache_map_path_for(root).unwrap().unwrap();
        assert_eq!(report.db_path, expected_cache_db, "{case}");
        assert!(report.db_path.starts_with(cache.path().join("und/maps")));

        // Private cache directories are 0o700 on Unix.
        let maps_mode = fs::metadata(cache.path().join("und/maps"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(maps_mode, 0o700, "{case}");
        let proj_cache_mode = fs::metadata(report.db_path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(proj_cache_mode, 0o700, "{case}");

        // Opening the cached map preserves in-cache metadata and fires the notice once.
        let store = Store::open(&report.db_path).unwrap();
        assert!(store.is_in_cache(), "{case}");
        assert!(store.is_mine(), "{case}");
        assert!(store.take_cache_notice().unwrap(), "{case}: first notice");
        assert!(
            !store.take_cache_notice().unwrap(),
            "{case}: second notice must be false"
        );
        assert!(
            !store.find_nodes("add").unwrap().is_empty(),
            "{case}: scanned symbols live in cached map"
        );

        // Second scan reuses the same cache map and never re-triggers the notice.
        let second = scan(&ScanOptions {
            root: root.to_path_buf(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert!(second.is_in_cache(), "{case}");
        assert_eq!(second.db_path, report.db_path, "{case}");
        assert!(
            !Store::open(&second.db_path)
                .unwrap()
                .take_cache_notice()
                .unwrap(),
            "{case}"
        );

        // open_existing_for_project resolves directly to the cached map.
        let existing = Store::open_existing_for_project(root)
            .unwrap()
            .expect("cached map exists");
        assert!(existing.is_in_cache(), "{case}");
        assert_eq!(existing.path(), report.db_path.as_path(), "{case}");

        // Pins and agent trail are turned off cleanly without writing to the project.
        assert!(Pins::load(root).unwrap().is_empty(), "{case}");
        let mut pins = Pins::default();
        pins.add("src/math.ts");
        let pin_err = pins.save(root).unwrap_err();
        assert!(
            pin_err.is::<PinsOffReadOnly>(),
            "{case}: expected PinsOffReadOnly, got {pin_err:#}"
        );
        assert_eq!(pin_err.to_string(), PINS_OFF_READ_ONLY, "{case}");
        assert!(!Pins::default_path(root).exists(), "{case}");

        assert!(Trail::of_project(root).unwrap().is_none(), "{case}");
        assert!(!Trail::default_path(root).exists(), "{case}");

        // Nothing was written into the project.
        if case == "case-d-ro-all-no-und" {
            assert!(!und_dir.exists(), "{case}: .und must not be created");
        } else {
            assert_eq!(
                fs::read(&project_db).ok(),
                db_bytes_before,
                "{case}: project graph.db must remain untouched"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn unwritable_cache_folder_returns_plain_read_only_map_error() {
    let _cache = CacheEnvGuard::new_read_only("unwritable-cache");
    let project = TempProject::new("unwritable-cache");
    set_mode(project.path(), 0o555);

    let err = scan(&ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap_err();
    assert!(
        err.is::<ReadOnlyMap>(),
        "expected ReadOnlyMap when cache is also read-only, got: {err:#}"
    );
}

#[cfg(unix)]
#[test]
fn symlink_in_project_or_cache_is_still_refused_with_linked_map() {
    use std::os::unix::fs::symlink;

    // 1. A symlink `.und` inside a read-only project must be refused with LinkedMap,
    // never silently bypassed into cache.
    let _cache = CacheEnvGuard::new("symlink-proj");
    let project = TempProject::new("symlink-proj");
    let target = project.path().join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    symlink(&target, project.path().join(DATA_DIR)).unwrap();
    set_mode(project.path(), 0o555);

    let err = scan(&ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap_err();
    assert!(
        err.is::<LinkedMap>(),
        "expected LinkedMap for symlink .und, got: {err:#}"
    );
    drop(project);
    drop(_cache);

    // 2. A symlink in place of `<cache>/und/maps` must be refused with LinkedMap.
    let cache = CacheEnvGuard::new("symlink-cache");
    let project = TempProject::new("symlink-cache");
    let decoy = cache.path().join("decoy");
    fs::create_dir_all(&decoy).unwrap();
    fs::create_dir_all(cache.path().join("und")).unwrap();
    symlink(&decoy, cache.path().join("und/maps")).unwrap();
    set_mode(project.path(), 0o555);

    let err = scan(&ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap_err();
    assert!(
        err.is::<LinkedMap>(),
        "expected LinkedMap for symlink cache maps dir, got: {err:#}"
    );
}
