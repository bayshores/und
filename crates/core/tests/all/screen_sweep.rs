//! The sweep of stored screenshots (`screen_sweep`): the images of a map
//! go only when und itself replaced that map in every folder it was seen
//! in, long enough ago, and each folder now holds another map. In every
//! other case they stay.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use und_core::screen_sweep::{self, DAY_MS, FILE_LIMIT, WAIT_MS};
use und_core::screens::{self, Shelf, Source};
use und_core::store::Store;
use und_core::{scan, ScanOptions};

const FUNCTION: &str = "src/api.ts#createScan";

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

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// A folder for the test with a settings folder in it, and copies of
/// `fixtures/webapp` made on demand.
struct Work {
    work: PathBuf,
    settings: PathBuf,
    shelf: Shelf,
}

impl Work {
    fn new(test: &str) -> Work {
        let work = crate::own_file::own_path(&format!("sweep-{test}"));
        let settings = work.join("settings");
        fs::create_dir_all(&settings).unwrap();
        Work {
            shelf: Shelf::at(&settings),
            settings,
            work,
        }
    }

    /// A scanned copy of the sample project at `name`.
    fn project(&self, name: &str) -> PathBuf {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
        let root = self.work.join(name);
        copy_folder(&from, &root);
        scan_at(&root);
        root
    }

    fn screens(&self) -> PathBuf {
        self.settings.join("screens")
    }

    /// Adds a screenshot of `color` to the map of `root`; its file.
    fn add(&self, root: &Path, color: [u8; 4]) -> PathBuf {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(8, 8, Rgba(color)));
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        screens::add_bytes(
            &store(root),
            &self.shelf,
            &bytes,
            FUNCTION,
            Source::Person,
            None,
        )
        .unwrap()
        .image
    }

    /// Lists the screenshots of the map of `root`, as und does when it
    /// shows them.
    fn list(&self, root: &Path) -> usize {
        screens::list(&store(root), &self.shelf).unwrap().len()
    }

    /// `und scan --fresh` in `root` at `when`.
    fn fresh(&self, root: &Path, when: i64) {
        let db = Store::default_path(root);
        screen_sweep::note_replaced(&self.shelf, &db, when);
        Store::start_fresh(&db).unwrap();
        scan_at(root);
    }

    fn maps_json(&self) -> String {
        fs::read_to_string(self.settings.join("screens.json")).unwrap_or_default()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn scan_at(root: &Path) {
    scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap();
}

fn store(root: &Path) -> Store {
    Store::open(&Store::default_path(root)).unwrap()
}

fn map_id(root: &Path) -> String {
    store(root).meta("map_id").unwrap().unwrap()
}

/// A file name the sweep counts as an image.
fn image_name(n: usize) -> String {
    format!("{n:064x}.png")
}

#[test]
fn a_map_und_replaced_loses_its_screenshots_after_the_wait_only() {
    let work = Work::new("replaced");
    let root = work.project("project");
    let old = map_id(&root);
    let red = work.add(&root, [255, 0, 0, 255]);
    let blue = work.add(&root, [0, 0, 255, 255]);
    let start = now();
    work.fresh(&root, start);
    let new = map_id(&root);
    assert_ne!(old, new);
    let green = work.add(&root, [0, 255, 0, 255]);

    let early = screen_sweep::sweep(&work.shelf, start + WAIT_MS - DAY_MS);
    assert_eq!(early, Default::default());
    assert!(red.is_file() && blue.is_file());

    let later = start + WAIT_MS + DAY_MS;
    let swept = screen_sweep::sweep(&work.shelf, later);
    assert_eq!(swept.maps.len(), 1, "{swept:?}");
    assert_eq!(swept.maps[0].map, old);
    assert_eq!(swept.maps[0].files, 2);
    assert!(swept.failed.is_empty(), "{swept:?}");
    assert!(!red.exists() && !blue.exists());
    assert!(!work.screens().join(&old).exists());
    // The new map's screenshot is not touched.
    assert!(green.is_file());
    assert_eq!(work.list(&root), 1);
    assert!(!work.maps_json().contains(&old));

    let text = swept.text(later);
    assert!(
        text.starts_with("und removed 2 stored screenshots of an older map of "),
        "{text}"
    );
    assert!(
        text.ends_with(", which `und scan --fresh` replaced 31 days ago\n"),
        "{text}"
    );
}

#[test]
fn a_second_copy_that_still_holds_the_map_keeps_its_screenshots() {
    let work = Work::new("copies");
    let first = work.project("first");
    let image = work.add(&first, [255, 0, 0, 255]);
    let id = map_id(&first);
    // A copy with its `.und` folder: the same map id, the same images.
    let second = work.work.join("second");
    copy_folder(&first, &second);
    // Scanned there, the same code: the map is bound to the copy (#398).
    scan_at(&second);
    assert_eq!(map_id(&second), id);
    assert_eq!(work.list(&second), 1);

    let start = now();
    work.fresh(&first, start);
    let later = start + WAIT_MS + DAY_MS;
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(image.is_file());
    assert_eq!(work.list(&second), 1);

    // Once und replaced it in the copy too, the images go.
    work.fresh(&second, start + 2 * DAY_MS);
    assert_eq!(
        screen_sweep::sweep(&work.shelf, later),
        Default::default(),
        "the second copy was replaced less than the wait ago"
    );
    let swept = screen_sweep::sweep(&work.shelf, later + 2 * DAY_MS);
    assert_eq!(swept.maps.len(), 1, "{swept:?}");
    assert_eq!(swept.maps[0].folders.len(), 2);
    assert!(swept
        .text(later + 2 * DAY_MS)
        .contains(" and 1 copy of it, "));
    assert!(!image.exists());
}

#[test]
fn a_folder_that_is_gone_or_moved_keeps_the_screenshots() {
    let work = Work::new("gone");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let start = now();
    work.fresh(&root, start);
    let later = start + WAIT_MS + DAY_MS;

    // Moved, or on a drive that is not plugged in: und cannot see the
    // folder, which proves nothing.
    let moved = work.work.join("moved");
    fs::rename(&root, &moved).unwrap();
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(image.is_file());

    // Deleted for good: still kept.
    fs::remove_dir_all(&moved).unwrap();
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(image.is_file());
}

#[test]
fn a_map_seen_again_after_its_replacement_keeps_the_screenshots() {
    let work = Work::new("seen-again");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let id = map_id(&root);
    let start = now();
    // Noted as replaced, but the scan never happened: the folder still
    // holds the map.
    screen_sweep::note_replaced(&work.shelf, &Store::default_path(&root), start);
    let later = start + WAIT_MS + DAY_MS;
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(image.is_file());

    // A copy moved elsewhere and shown again clears the replacement.
    let moved = work.work.join("moved");
    copy_folder(&root, &moved);
    scan_at(&moved);
    work.fresh(&root, start);
    assert_eq!(work.list(&moved), 1);
    assert_eq!(map_id(&moved), id);
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(image.is_file());
}

#[test]
fn screenshots_the_list_does_not_know_are_kept() {
    let work = Work::new("unknown");
    let root = work.project("project");
    let id = map_id(&root);
    // A map folder from before the list, with no entry in it.
    let folder = work.screens().join("0123456789abcdef0123456789abcdef");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(image_name(1)), b"x").unwrap();
    // And a map und replaced, where nothing was ever listed.
    let other = work.screens().join(&id);
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join(image_name(2)), b"x").unwrap();
    let start = now();
    work.fresh(&root, start);

    let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
    assert_eq!(swept, Default::default());
    assert!(folder.join(image_name(1)).is_file());
    assert!(other.join(image_name(2)).is_file());
}

#[test]
fn a_map_id_that_starts_another_is_not_mistaken_for_it() {
    let work = Work::new("prefix");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let id = map_id(&root);
    // Folders whose names start with the id, or that the id starts with.
    let longer = work.screens().join(format!("{id}0"));
    let shorter = work.screens().join(&id[..31]);
    for folder in [&longer, &shorter] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(image_name(1)), b"x").unwrap();
    }
    // And a list entry under the shorter name, replaced long ago.
    let list = work.settings.join("screens.json");
    let text = fs::read_to_string(&list).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let entry = json["maps"][&id].clone();
    json["maps"][&id[..31]] = entry;
    fs::write(&list, serde_json::to_string(&json).unwrap()).unwrap();

    let start = now();
    work.fresh(&root, start);
    let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
    assert_eq!(swept.maps.len(), 1, "{swept:?}");
    assert_eq!(swept.maps[0].map, id);
    assert!(!image.exists());
    assert!(longer.join(image_name(1)).is_file());
    assert!(shorter.join(image_name(1)).is_file());
    assert!(work.maps_json().contains(&id[..31]));
}

#[test]
fn other_files_in_a_map_folder_stay_and_so_does_the_folder() {
    let work = Work::new("other-files");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let id = map_id(&root);
    let folder = work.screens().join(&id);
    fs::write(folder.join("notes.txt"), b"mine").unwrap();
    fs::create_dir(folder.join(image_name(9))).unwrap();
    let start = now();
    work.fresh(&root, start);

    let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
    assert_eq!(swept.maps[0].files, 1);
    assert!(!image.exists());
    assert!(folder.join("notes.txt").is_file());
    assert!(folder.join(image_name(9)).is_dir());
    // Still listed, so a later sweep looks again.
    assert!(work.maps_json().contains(&id));
}

#[test]
fn one_sweep_deletes_at_most_the_limit_and_the_next_one_the_rest() {
    let work = Work::new("limit");
    let root = work.project("project");
    work.add(&root, [255, 0, 0, 255]);
    let id = map_id(&root);
    let folder = work.screens().join(&id);
    for n in 0..FILE_LIMIT + 1 {
        fs::write(folder.join(image_name(n + 100)), b"").unwrap();
    }
    let start = now();
    work.fresh(&root, start);
    let later = start + WAIT_MS + DAY_MS;

    let first = screen_sweep::sweep(&work.shelf, later);
    assert_eq!(first.maps[0].files, FILE_LIMIT);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    let second = screen_sweep::sweep(&work.shelf, later);
    assert_eq!(second.maps[0].files, 2);
    assert!(!folder.exists());
}

#[test]
fn a_sweep_runs_at_most_once_a_day() {
    let work = Work::new("daily");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let start = now();
    work.fresh(&root, start);
    let later = start + WAIT_MS + DAY_MS;

    assert!(screen_sweep::sweep_if_due(&work.shelf, start + DAY_MS).is_some());
    assert!(screen_sweep::sweep_if_due(&work.shelf, later).is_some());
    assert!(!image.exists());
    work.add(&root, [0, 0, 255, 255]);
    assert!(screen_sweep::sweep_if_due(&work.shelf, later + DAY_MS / 2).is_none());
}

#[test]
fn no_list_means_no_sweep_and_no_file() {
    let work = Work::new("no-list");
    assert!(screen_sweep::sweep_if_due(&work.shelf, now()).is_none());
    assert_eq!(screen_sweep::sweep(&work.shelf, now()), Default::default());
    assert!(!work.screens().exists());
}

#[test]
fn a_list_that_is_not_unds_deletes_nothing() {
    let work = Work::new("bad-list");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let start = now();
    work.fresh(&root, start);
    fs::write(work.settings.join("screens.json"), b"{ not json").unwrap();
    let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
    assert_eq!(swept, Default::default());
    assert!(image.is_file());
}

/// Another und that holds the lock on the list.
fn hold_lock(work: &Work) -> fs::File {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(work.settings.join("screens.lock"))
        .unwrap();
    file.try_lock().unwrap();
    file
}

#[test]
fn while_another_und_holds_the_lock_nothing_is_noted_or_deleted() {
    let work = Work::new("locked");
    let first = work.project("first");
    let image = work.add(&first, [255, 0, 0, 255]);
    let second = work.work.join("second");
    copy_folder(&first, &second);
    scan_at(&second);
    let start = now();
    work.fresh(&first, start);
    let later = start + WAIT_MS + DAY_MS;

    let lock = hold_lock(&work);
    let before = work.maps_json();
    // The copy is listed while the lock is held: not noted.
    assert_eq!(work.list(&second), 1);
    assert_eq!(work.maps_json(), before);
    // And no sweep deletes anything.
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(screen_sweep::sweep_if_due(&work.shelf, later).is_none());
    assert!(image.is_file());
    assert_eq!(work.maps_json(), before);

    drop(lock);
    // Listed again once the lock is free, the copy keeps the images.
    assert_eq!(work.list(&second), 1);
    assert_eq!(screen_sweep::sweep(&work.shelf, later), Default::default());
    assert!(image.is_file());
}

/// The name, size and change time of every file in `folder`.
fn files_of(folder: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let meta = fs::symlink_metadata(entry.path()).unwrap();
            (
                entry.file_name().to_string_lossy().to_string(),
                meta.len(),
                meta.modified().unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn a_sweep_writes_and_makes_nothing_in_a_projects_und_folder() {
    let work = Work::new("untouched");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let start = now();
    work.fresh(&root, start);
    let data = root.join(".und");
    // The map open in und, as while the app shows it: `-wal` and `-shm`
    // are there, and a reader that uses them would write to `-shm`.
    let open = store(&root);
    open.meta("map_id").unwrap();
    let before = files_of(&data);
    assert!(
        before.iter().any(|(name, ..)| name == "graph.db-shm"),
        "{before:?}"
    );
    std::thread::sleep(std::time::Duration::from_millis(20));

    let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
    assert_eq!(swept.maps.len(), 1, "{swept:?}");
    assert!(!image.exists());
    assert_eq!(files_of(&data), before);
}

#[test]
fn a_last_sweep_in_the_future_counts_as_due() {
    let work = Work::new("future");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let start = now();
    work.fresh(&root, start);
    let list = work.settings.join("screens.json");
    let mut json: serde_json::Value = serde_json::from_str(&work.maps_json()).unwrap();
    json["last_sweep"] = i64::MAX.into();
    fs::write(&list, json.to_string()).unwrap();

    let later = start + WAIT_MS + DAY_MS;
    let swept = screen_sweep::sweep_if_due(&work.shelf, later).unwrap();
    assert_eq!(swept.maps.len(), 1, "{swept:?}");
    assert!(!image.exists());
    assert!(screen_sweep::sweep_if_due(&work.shelf, later + 1).is_none());
}

#[test]
fn times_far_out_of_range_in_a_hand_edited_list_do_not_overflow() {
    let work = Work::new("min-time");
    let root = work.project("project");
    let image = work.add(&root, [255, 0, 0, 255]);
    let id = map_id(&root);
    let list = work.settings.join("screens.json");
    let mut json: serde_json::Value = serde_json::from_str(&work.maps_json()).unwrap();
    for place in json["maps"][&id]["folders"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        place["seen"] = i64::MIN.into();
        place["retired"] = i64::MIN.into();
    }
    json["last_sweep"] = i64::MIN.into();
    fs::write(&list, json.to_string()).unwrap();

    // The folder still holds the map: kept, with no overflow on the way.
    let swept = screen_sweep::sweep_if_due(&work.shelf, now()).unwrap();
    assert_eq!(swept, Default::default());
    assert!(image.is_file());
    // Seen again, with a time far out of range on file.
    assert_eq!(work.list(&root), 1);
    let text = screen_sweep::Swept {
        maps: vec![screen_sweep::SweptMap {
            map: id,
            folders: vec!["p".into()],
            retired: i64::MIN,
            files: 1,
        }],
        failed: Vec::new(),
    }
    .text(i64::MAX);
    assert!(text.starts_with("und removed 1 stored screenshot of an older map of p"));
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn a_link_inside_a_map_folder_is_removed_not_what_it_points_at() {
        let work = Work::new("link-inside");
        let root = work.project("project");
        work.add(&root, [255, 0, 0, 255]);
        let id = map_id(&root);
        let outside = work.work.join("outside.png");
        fs::write(&outside, b"the person's file").unwrap();
        let link = work.screens().join(&id).join(image_name(7));
        symlink(&outside, &link).unwrap();
        let start = now();
        work.fresh(&root, start);

        let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
        assert_eq!(swept.maps[0].files, 2, "{swept:?}");
        assert!(fs::symlink_metadata(&link).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"the person's file");
    }

    #[test]
    fn a_map_folder_that_is_a_link_is_left_with_what_it_points_at() {
        let work = Work::new("link-folder");
        let root = work.project("project");
        work.add(&root, [255, 0, 0, 255]);
        let id = map_id(&root);
        let folder = work.screens().join(&id);
        let outside = work.work.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(image_name(3)), b"the person's file").unwrap();
        fs::remove_dir_all(&folder).unwrap();
        symlink(&outside, &folder).unwrap();
        let start = now();
        work.fresh(&root, start);

        let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
        assert!(swept.maps.is_empty(), "{swept:?}");
        assert_eq!(swept.failed.len(), 1);
        assert!(
            swept.failed[0].ends_with(" is not a plain folder, so und left it as it is"),
            "{swept:?}"
        );
        assert!(outside.join(image_name(3)).is_file());
        assert!(fs::symlink_metadata(&folder)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn a_screens_folder_that_is_a_link_is_not_swept() {
        let work = Work::new("link-screens");
        let root = work.project("project");
        let image = work.add(&root, [255, 0, 0, 255]);
        let start = now();
        work.fresh(&root, start);
        // `screens` moved elsewhere and linked back.
        let elsewhere = work.work.join("elsewhere");
        fs::rename(work.screens(), &elsewhere).unwrap();
        symlink(&elsewhere, work.screens()).unwrap();
        let moved_image = elsewhere.join(image.strip_prefix(work.screens()).unwrap());

        let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
        assert_eq!(swept, Default::default());
        assert!(moved_image.is_file());
    }

    #[test]
    fn a_planted_shm_link_keeps_the_screenshots_and_the_und_folder_as_it_is() {
        let work = Work::new("shm-link");
        let root = work.project("project");
        let image = work.add(&root, [255, 0, 0, 255]);
        let start = now();
        work.fresh(&root, start);
        let data = root.join(".und");
        let _ = fs::remove_file(data.join("graph.db-shm"));
        let outside = work.work.join("outside-shm");
        fs::write(&outside, b"the person's file").unwrap();
        symlink(&outside, data.join("graph.db-shm")).unwrap();
        let before = files_of(&data);

        let swept = screen_sweep::sweep(&work.shelf, start + WAIT_MS + DAY_MS);
        assert_eq!(swept, Default::default());
        assert!(image.is_file());
        assert_eq!(files_of(&data), before);
        assert_eq!(fs::read(&outside).unwrap(), b"the person's file");
    }

    #[test]
    fn a_read_only_settings_folder_keeps_everything_and_says_so() {
        let work = Work::new("read-only");
        let root = work.project("project");
        let image = work.add(&root, [255, 0, 0, 255]);
        let id = map_id(&root);
        let start = now();
        work.fresh(&root, start);
        let later = start + WAIT_MS + DAY_MS;
        let folder = work.screens().join(&id);
        let read_only = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
        };
        read_only(&folder, 0o555);
        read_only(&work.screens(), 0o555);
        read_only(&work.settings, 0o555);

        // The list cannot be written: no sweep at all.
        assert!(screen_sweep::sweep_if_due(&work.shelf, later).is_none());
        // Asked anyway, the sweep says what it could not remove.
        let swept = screen_sweep::sweep(&work.shelf, later);
        assert!(swept.maps.is_empty(), "{swept:?}");
        assert_eq!(swept.failed.len(), 1, "{swept:?}");
        assert!(swept.failed[0].starts_with("und could not remove "));
        assert!(swept.failed[0].ends_with(". it tries again after a later scan"));
        assert!(image.is_file());
        // Listing still works and writes nothing.
        let before = work.maps_json();
        assert_eq!(work.list(&root), 0);
        assert_eq!(work.maps_json(), before);

        read_only(&work.settings, 0o755);
        read_only(&work.screens(), 0o755);
        read_only(&folder, 0o755);
    }
}
