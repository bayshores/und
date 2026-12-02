//! The trail, pins and understood files in `.und`: written without
//! following a link, and used only next to the person's own map they
//! were written for.

use std::fs;
use std::path::PathBuf;

use rusqlite::Connection;
use und_core::catchup::Understood;
use und_core::pins::Pins;
use und_core::store::Store;
use und_core::trail::{NewEvent, Trail, TrailKind};
use und_core::trust::NotYours;

/// A project folder with one source file, and a folder outside of it.
struct Project {
    work: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let work = std::env::temp_dir().join(format!("und-files-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.ts"), "export const a = 1;\n").unwrap();
        fs::create_dir_all(work.join("outside")).unwrap();
        Project { work, root }
    }

    fn data(&self) -> PathBuf {
        self.root.join(".und")
    }

    /// Makes the person's own map.
    fn map(&self) {
        assert!(Store::open(&Store::default_path(&self.root))
            .unwrap()
            .is_mine());
    }

    /// Makes the map look like one another person made.
    fn make_foreign(&self) {
        Connection::open(Store::default_path(&self.root))
            .unwrap()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
                [&"ab".repeat(32)],
            )
            .unwrap();
    }

    fn pins_and_understood(&self) {
        let mut pins = Pins::default();
        pins.add("src/a.ts");
        pins.save(&self.root).unwrap();
        let mut understood = Understood::default();
        understood.know("src/a.ts", "h1");
        understood.save(&self.root).unwrap();
    }

    fn record(&self) {
        let trail = Trail::of_project(&self.root).unwrap().unwrap();
        trail
            .record(&NewEvent {
                session: "s1".into(),
                agent: "claude-code".into(),
                kind: TrailKind::Read,
                path: Some("src/a.ts".into()),
                detail: None,
            })
            .unwrap();
    }

    fn trail_events(&self) -> usize {
        Trail::of_project(&self.root)
            .unwrap()
            .map_or(0, |trail| trail.recent(100).unwrap().len())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

#[test]
fn the_files_of_the_persons_own_map_are_kept() {
    let project = Project::new("own");
    project.map();
    project.pins_and_understood();
    project.record();
    assert_eq!(Pins::load(&project.root).unwrap().list(), ["src/a.ts"]);
    let understood = Understood::load(&project.root).unwrap();
    assert_eq!(understood.known.len(), 1);
    assert_eq!(project.trail_events(), 1);
}

#[test]
fn the_files_of_a_foreign_map_are_not_shown_or_written() {
    let project = Project::new("foreign");
    project.map();
    project.pins_and_understood();
    project.record();
    project.make_foreign();

    assert!(Pins::load(&project.root).unwrap().is_empty());
    assert_eq!(
        Understood::load(&project.root).unwrap(),
        Understood::default()
    );
    assert!(Trail::of_project(&project.root).unwrap().is_none());
    let mut pins = Pins::default();
    pins.add("src/a.ts");
    let refused = pins.save(&project.root).unwrap_err();
    assert!(refused.downcast_ref::<NotYours>().is_some(), "{refused:#}");
    assert!(Understood::default()
        .save(&project.root)
        .unwrap_err()
        .downcast_ref::<NotYours>()
        .is_some());
}

#[test]
fn files_that_came_without_a_map_are_not_mixed_into_the_new_one() {
    let project = Project::new("shipped");
    // A `.und` folder as a project could ship it: pins, marks and a trail
    // that name some map, but no map.
    let data = project.data();
    fs::create_dir_all(&data).unwrap();
    let id = "0123456789abcdef0123456789abcdef";
    fs::write(
        data.join("pins.json"),
        format!(r#"{{"map": "{id}", "pins": ["src/a.ts"]}}"#),
    )
    .unwrap();
    fs::write(
        data.join("understood.json"),
        format!(r#"{{"map": "{id}", "seen_event": 9, "known": {{"src/a.ts": "h1"}}}}"#),
    )
    .unwrap();
    let trail = Connection::open(data.join("trail.db")).unwrap();
    trail
        .execute_batch(&format!(
            "CREATE TABLE events (id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL,
                 session TEXT NOT NULL, agent TEXT NOT NULL, kind TEXT NOT NULL, path TEXT,
                 detail TEXT);
             INSERT INTO events (at_ms, session, agent, kind, path)
                 VALUES (1, 's0', 'someone', 'edit', 'src/a.ts');
             CREATE TABLE trail_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO trail_meta VALUES ('map', '{id}');"
        ))
        .unwrap();
    drop(trail);
    // Without a map, none of it is used.
    assert!(Pins::load(&project.root).unwrap().is_empty());
    assert!(Trail::of_project(&project.root).unwrap().is_none());

    // The person's map is made: still none of it.
    project.map();
    assert!(Pins::load(&project.root).unwrap().is_empty());
    assert_eq!(
        Understood::load(&project.root).unwrap(),
        Understood::default()
    );
    assert_eq!(project.trail_events(), 0, "the trail starts empty");
    // What the person does from now on is kept.
    project.record();
    assert_eq!(project.trail_events(), 1);
    project.pins_and_understood();
    assert_eq!(Pins::load(&project.root).unwrap().list(), ["src/a.ts"]);
}

#[cfg(unix)]
#[test]
fn links_in_the_und_folder_are_never_followed() {
    use std::os::unix::fs::symlink;

    use und_core::trust::LinkedMap;

    let is_linked = |error: anyhow::Error| error.downcast_ref::<LinkedMap>().is_some();

    let project = Project::new("links");
    project.map();
    let outside = project.work.join("outside");
    let persons = outside.join("notes.txt");
    fs::write(&persons, "the person's own file").unwrap();
    let data = project.data();

    // A link in place of the pins or the understood file: refused, and
    // the person's file stays as it is.
    for name in ["pins.json", "understood.json"] {
        symlink(&persons, data.join(name)).unwrap();
    }
    let mut pins = Pins::default();
    pins.add("src/a.ts");
    assert!(is_linked(pins.save(&project.root).unwrap_err()));
    assert!(is_linked(
        Understood::default().save(&project.root).unwrap_err()
    ));
    assert!(is_linked(Pins::load(&project.root).unwrap_err()));
    assert!(is_linked(Understood::load(&project.root).unwrap_err()));
    assert_eq!(
        fs::read_to_string(&persons).unwrap(),
        "the person's own file"
    );
    // The names an older und wrote under first are not used anymore.
    for name in ["pins.json", "understood.json"] {
        fs::remove_file(data.join(name)).unwrap();
        symlink(&persons, data.join(format!("{name}.new"))).unwrap();
    }
    pins.save(&project.root).unwrap();
    Understood::default().save(&project.root).unwrap();
    assert_eq!(
        fs::read_to_string(&persons).unwrap(),
        "the person's own file"
    );
    assert!(!fs::symlink_metadata(data.join("pins.json"))
        .unwrap()
        .file_type()
        .is_symlink());

    // A trail that is a link pointing nowhere: SQLite would make a file
    // where it points.
    let target = outside.join("made-by-sqlite.db");
    symlink(&target, data.join("trail.db")).unwrap();
    assert!(is_linked(Trail::of_project(&project.root).err().unwrap()));
    assert!(!target.exists());
    fs::remove_file(data.join("trail.db")).unwrap();
    // Or its `-wal` file.
    symlink(&persons, data.join("trail.db-wal")).unwrap();
    assert!(is_linked(Trail::of_project(&project.root).err().unwrap()));
    assert_eq!(
        fs::read_to_string(&persons).unwrap(),
        "the person's own file"
    );
}

/// The trail of a project whose `.und` folder holds nothing yet.
#[test]
fn a_project_und_was_never_used_on_has_no_trail() {
    let project = Project::new("unused");
    assert!(Trail::of_project(&project.root).unwrap().is_none());
    assert!(!project.data().exists());
}
