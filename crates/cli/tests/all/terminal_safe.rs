//! A file name with terminal escape codes is shown, never obeyed: no
//! command prints the escape sign itself.

#![cfg(unix)]

use std::fs;
use std::path::PathBuf;

#[test]
fn escape_codes_in_a_file_name_do_not_reach_the_terminal() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-terminal-safe");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let evil = "x\u{1b}[31mRED\u{1b}]0;title\u{7}";
    fs::write(
        root.join("src").join(format!("{evil}.ts")),
        "export function evil() { return 1 }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/b.ts"),
        format!(
            "import {{ evil }} from \"./{evil}\"\nexport function caller() {{ return evil() }}\n"
        ),
    )
    .unwrap();
    for args in [
        vec!["scan", ".", "--files"],
        vec!["query", "callers", "evil"],
        vec!["query", "about", "evil"],
        vec!["query", "def", "nothing\u{1b}[2J"],
        vec!["pack", "evil"],
        vec!["tour"],
    ] {
        let output = crate::common::und_program()
            .args(&args)
            .current_dir(&root)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !out.contains('\u{1b}') && !out.contains('\u{7}'),
            "{args:?}: {out:?}"
        );
        assert!(!err.contains('\u{1b}'), "{args:?}: {err:?}");
        let names_the_file = args[0] != "tour" && !args.contains(&"nothing\u{1b}[2J");
        if names_the_file {
            assert!(out.contains("x\u{FFFD}[31mRED"), "{args:?}: {out:?}");
        }
    }
    let _ = fs::remove_dir_all(&root);
}
