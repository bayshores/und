//! `und screenshot add`, `list` and `remove`, run as a program on a copy
//! of `fixtures/webapp`, with a settings folder of the test's own.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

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

/// A copy of the sample project and a settings folder, both new.
fn project(test: &str) -> (PathBuf, PathBuf) {
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("screenshot-{test}"));
    let _ = fs::remove_dir_all(&work);
    let root = work.join("project");
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &root,
    );
    (root, work.join("settings"))
}

/// Runs `und` in `root` as the person whose settings are in `settings`.
fn und(root: &Path, settings: &Path, args: &[&str]) -> Output {
    crate::common::und_program()
        .args(args)
        .current_dir(root)
        .env("UND_SETTINGS_DIR", settings)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

fn png() -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(8, 6, image::Rgba([20, 120, 220, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    bytes
}

#[test]
fn a_screenshot_is_added_listed_and_taken_away() {
    let (root, settings) = project("flow");
    fs::write(root.join("shot.png"), png()).unwrap();

    let added = und(
        &root,
        &settings,
        &["screenshot", "add", "shot.png", "--at", "createScan"],
    );
    assert!(added.status.success(), "{}", text(&added.stderr));
    assert_eq!(
        text(&added.stdout),
        "und added the screenshot as number 1 for src/api.ts#createScan. `und screenshot list` shows all of them\n"
    );
    // The full id as `und query` prints it works the same.
    let again = und(
        &root,
        &settings,
        &[
            "screenshot",
            "add",
            "shot.png",
            "--at",
            "src/api.ts#getScan",
        ],
    );
    assert!(again.status.success(), "{}", text(&again.stderr));
    let stored: Vec<_> = fs::read_dir(settings.join("screens"))
        .unwrap()
        .flat_map(|map| fs::read_dir(map.unwrap().path()).unwrap())
        .collect();
    assert_eq!(stored.len(), 1, "one image, stored once");

    let listed = text(&und(&root, &settings, &["screenshot", "list"]).stdout);
    assert!(
        listed.starts_with(
            "1  src/api.ts#createScan  added by you just now\n2  src/api.ts#getScan  added by you just now\n"
        ),
        "{listed}"
    );
    assert!(
        listed.contains("they never leave your computer"),
        "{listed}"
    );

    let removed = und(&root, &settings, &["screenshot", "remove", "1"]);
    assert_eq!(text(&removed.stdout), "und took screenshot 1 away\n");
    let gone = und(&root, &settings, &["screenshot", "remove", "1"]);
    assert_eq!(gone.status.code(), Some(1));
    assert_eq!(
        text(&gone.stderr),
        "error: this map has no screenshot 1. `und screenshot list` shows their numbers\n"
    );
    und(&root, &settings, &["screenshot", "remove", "2"]);
    assert_eq!(
        text(&und(&root, &settings, &["screenshot", "list"]).stdout),
        "this project has no screenshots yet. add one with `und screenshot add <image> --at <function>`\n"
    );
    let _ = fs::remove_dir_all(root.parent().unwrap());
}

#[test]
fn a_file_that_is_no_image_is_refused_with_one_sentence() {
    let (root, settings) = project("refused");
    fs::write(root.join("notes.png"), "a text file, named like an image").unwrap();
    let refused = und(
        &root,
        &settings,
        &["screenshot", "add", "notes.png", "--at", "createScan"],
    );
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        text(&refused.stderr),
        "error: notes.png is not a PNG, JPEG or WebP image, so und did not add it\n"
    );
    assert!(!settings.join("screens").exists());
    let _ = fs::remove_dir_all(root.parent().unwrap());
}

#[test]
fn a_wrong_function_name_gets_the_nearest_real_names() {
    let (root, settings) = project("near");
    fs::write(root.join("shot.png"), png()).unwrap();
    let refused = und(
        &root,
        &settings,
        &["screenshot", "add", "shot.png", "--at", "createScna"],
    );
    assert_eq!(refused.status.code(), Some(1));
    let said = text(&refused.stderr);
    assert!(
        said.starts_with("error: nothing on the map is called `createScna`. the nearest names are `src/api.ts#createScan`"),
        "{said}"
    );
    assert!(said.contains("`und query def <name>`"), "{said}");
    let _ = fs::remove_dir_all(root.parent().unwrap());
}

#[test]
fn a_fresh_scan_marks_the_old_screenshots_and_a_later_scan_removes_them() {
    let (root, settings) = project("sweep");
    fs::write(root.join("shot.png"), png()).unwrap();
    let added = und(
        &root,
        &settings,
        &["screenshot", "add", "shot.png", "--at", "createScan"],
    );
    assert!(added.status.success(), "{}", text(&added.stderr));
    let screens = settings.join("screens");
    let old: Vec<PathBuf> = fs::read_dir(&screens)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(old.len(), 1);

    let fresh = und(&root, &settings, &["scan", "--fresh"]);
    assert!(fresh.status.success(), "{}", text(&fresh.stderr));
    assert!(!text(&fresh.stdout).contains("und removed"));
    let list = settings.join("screens.json");
    let mut json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&list).unwrap()).unwrap();
    let id = old[0].file_name().unwrap().to_str().unwrap().to_string();
    let folders = json["maps"][&id]["folders"].as_object_mut().unwrap();
    assert_eq!(folders.len(), 1);
    let place = folders.values_mut().next().unwrap();
    assert!(place["retired"].is_i64(), "{json}");
    // The old screenshots stay for now.
    assert!(old[0].is_dir());

    // 31 days later, as far as the list knows.
    let month = 31 * 24 * 60 * 60 * 1000;
    let retired = place["retired"].as_i64().unwrap() - month;
    place["retired"] = retired.into();
    json["last_sweep"] = 0.into();
    fs::write(&list, json.to_string()).unwrap();
    let later = und(&root, &settings, &["scan"]);
    assert!(later.status.success(), "{}", text(&later.stderr));
    let out = text(&later.stdout);
    assert!(
        out.contains("\nund removed 1 stored screenshot of an older map of "),
        "{out}"
    );
    assert!(
        out.ends_with(", which `und scan --fresh` replaced 31 days ago\n"),
        "{out}"
    );
    assert!(!old[0].exists());
}
