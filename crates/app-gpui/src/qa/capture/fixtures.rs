//! Isolated RAII fixture directories and project preparation helpers for
//! macOS offscreen Metal PNG capture (`qa/capture`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// RAII temporary folder cleaned up automatically on normal exit or panic.
pub(super) struct CaptureDir(PathBuf);

impl CaptureDir {
    pub(super) fn new(tag: &str) -> Result<Self, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("und-qa-capture-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).map_err(|err| format!("mkdir {}: {err}", path.display()))?;
        Ok(Self(path))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for CaptureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir_checked(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|err| format!("mkdir {}: {err}", to.display()))?;
    let entries =
        std::fs::read_dir(from).map_err(|err| format!("read_dir {}: {err}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("dir entry in {}: {err}", from.display()))?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir_checked(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)
                .map_err(|err| format!("copy {} -> {}: {err}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

pub(super) fn prepare_webapp_copy(scratch: &Path) -> Result<PathBuf, String> {
    let root = scratch.join("webapp");
    copy_dir_checked(&repo_root().join("fixtures/webapp"), &root)?;
    let run_git = |args: &[&str]| -> Result<(), String> {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=QA", "-c", "user.email=qa@example.com"])
            .args(args)
            .current_dir(&root)
            .output()
            .map_err(|err| format!("spawn git {args:?}: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    };
    run_git(&["init", "-q"])?;
    run_git(&["add", "-A"])?;
    run_git(&["commit", "-q", "-m", "Initial webapp"])?;
    let api_file = root.join("src/api.ts");
    let mut src = std::fs::read_to_string(&api_file)
        .map_err(|err| format!("read {}: {err}", api_file.display()))?;
    src.push_str("\nexport function qaHealthCheck() { return 'ok'; }\n");
    std::fs::write(&api_file, src).map_err(|err| format!("write {}: {err}", api_file.display()))?;
    Ok(root)
}

pub(super) fn prepare_explained_webapp_copy(scratch: &Path) -> Result<PathBuf, String> {
    let root = scratch.join("webapp-explained");
    let repo = repo_root();
    copy_dir_checked(&repo.join("fixtures/webapp"), &root)?;
    let report = und_core::scan(&und_core::ScanOptions {
        root: root.clone(),
        db_path: None,
        force: true,
    })
    .map_err(|err| format!("scan explained webapp: {err}"))?;
    let mut store = und_core::store::Store::open(&report.db_path)
        .map_err(|err| format!("open explained store: {err}"))?;
    let good = std::fs::read_to_string(repo.join("crates/core/tests/explain/good.json"))
        .map_err(|err| format!("read good.json: {err}"))?;
    und_core::explain::apply_features(&mut store, &good, "Claude Code")
        .map_err(|err| format!("apply features: {err}"))?;
    for key in [
        "uploading-a-video",
        "looking-at-past-scans",
        "keeping-scans-on-the-server",
    ] {
        let way_path = repo.join(format!("crates/core/tests/explain/way-{key}.json"));
        let way = std::fs::read_to_string(&way_path)
            .map_err(|err| format!("read {}: {err}", way_path.display()))?;
        und_core::explain::apply_way(&mut store, key, &way)
            .map_err(|err| format!("apply way {key}: {err}"))?;
    }
    Ok(root)
}

pub(super) fn prepare_notebook_copy(scratch: &Path, cfg_dir: &Path) -> Result<PathBuf, String> {
    let root = scratch.join("notebook-ds");
    copy_dir_checked(&repo_root().join("fixtures/notebook-ds"), &root)?;
    let shelf = und_core::screens::Shelf::at(cfg_dir);
    und_core::scan::scan_with_shelf(
        &und_core::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        },
        &shelf,
    )
    .map_err(|err| format!("scan notebook-ds: {err}"))?;
    Ok(root)
}
