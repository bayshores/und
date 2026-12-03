//! The hash of each function's own lines, kept by the scan: it follows
//! the code of the function, not its place in the file.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use rusqlite::Connection;
use und_core::model::NodeKind;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions, ScanReport};

const CODE: &str = "export class Cart {
  add(item: string) {
    return item;
  }
  remove(item: string) {
    return item.trim();
  }
}

export function createScan() {
  return 1;
}

export function deleteScan() {
  return 2;
}
";

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("und-body-hash-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/api.ts"), CODE).unwrap();
        Project { root }
    }

    fn scan(&self) -> ScanReport {
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap()
    }

    fn write(&self, text: &str) {
        fs::write(self.root.join("src/api.ts"), text).unwrap();
    }

    fn db(&self) -> PathBuf {
        Store::default_path(&self.root)
    }

    /// The hash of every function and class, and its first line, by id.
    fn hashes(&self) -> BTreeMap<String, (Option<String>, u32)> {
        let store = Store::open(&self.db()).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let mut found = BTreeMap::new();
        for (at, node) in index.nodes().iter().enumerate() {
            if matches!(node.kind, NodeKind::Function | NodeKind::Class) {
                let hash = index.body_hash(at).map(str::to_string);
                found.insert(node.id.clone(), (hash, node.start_line.unwrap()));
            }
        }
        found
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn hash<'a>(all: &'a BTreeMap<String, (Option<String>, u32)>, id: &str) -> &'a str {
    all[&format!("src/api.ts#{id}")]
        .0
        .as_deref()
        .unwrap_or_else(|| panic!("{id} has a hash"))
}

#[test]
fn every_function_and_class_has_a_hash_and_nothing_else_does() {
    let project = Project::new("every");
    project.scan();
    let all = project.hashes();
    assert_eq!(all.len(), 5, "{:?}", all.keys());
    for (id, (hash, _)) in &all {
        assert_eq!(hash.as_ref().map(String::len), Some(32), "{id}");
    }
    let store = Store::open(&project.db()).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let file = index
        .nodes()
        .iter()
        .position(|node| node.kind == NodeKind::File)
        .unwrap();
    assert_eq!(index.body_hash(file), None);
}

#[test]
fn changing_one_function_changes_only_its_hash() {
    let project = Project::new("change");
    project.scan();
    let before = project.hashes();
    project.write(&CODE.replace("return 2;", "return 3;"));
    project.scan();
    let after = project.hashes();
    for id in ["Cart", "Cart.add", "Cart.remove", "createScan"] {
        assert_eq!(hash(&before, id), hash(&after, id), "{id}");
    }
    assert_ne!(hash(&before, "deleteScan"), hash(&after, "deleteScan"));
    // A change inside one method changes that method, and not the class
    // around it nor the other method.
    project.write(&CODE.replace("item.trim()", "item.toUpperCase()"));
    project.scan();
    let inner = project.hashes();
    assert_ne!(hash(&before, "Cart.remove"), hash(&inner, "Cart.remove"));
    assert_eq!(hash(&before, "Cart.add"), hash(&inner, "Cart.add"));
    assert_eq!(hash(&before, "Cart"), hash(&inner, "Cart"));
}

#[test]
fn a_line_added_above_moves_a_function_and_keeps_its_hash() {
    let project = Project::new("moved");
    project.scan();
    let before = project.hashes();
    project.write(&format!("// A line above.\n// And one more.\n{CODE}"));
    project.scan();
    let after = project.hashes();
    for id in ["Cart", "Cart.add", "createScan", "deleteScan"] {
        let id = format!("src/api.ts#{id}");
        assert_eq!(after[&id].1, before[&id].1 + 2, "{id} moved down");
        assert_eq!(after[&id].0, before[&id].0, "{id} kept its hash");
    }
}

#[test]
fn a_file_saved_with_windows_line_endings_gives_the_same_hashes() {
    let project = Project::new("crlf");
    project.scan();
    let before = project.hashes();
    project.write(&CODE.replace('\n', "\r\n"));
    project.scan();
    assert_eq!(project.hashes(), before);
}

#[test]
fn an_old_map_opens_without_a_hash_and_gets_it_at_the_next_scan() {
    let project = Project::new("old");
    project.scan();
    let before = project.hashes();
    // A map made before the column existed.
    {
        let conn = Connection::open(project.db()).unwrap();
        conn.execute("ALTER TABLE nodes DROP COLUMN body_hash", [])
            .unwrap();
    }
    // Opening adds the column, keeps the cached facts, and reads every
    // hash as not known.
    let store = Store::open(&project.db()).unwrap();
    assert!(!store.cached_files().unwrap().is_empty());
    drop(store);
    let unknown = project.hashes();
    assert_eq!(unknown.len(), before.len());
    assert!(unknown.values().all(|(hash, _)| hash.is_none()));
    // The next scan reads nothing again and has them all.
    let report = project.scan();
    assert_eq!(report.reparsed, 0);
    assert_eq!(project.hashes(), before);
}
