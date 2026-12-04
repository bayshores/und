//! A file name with signs a terminal obeys or hides (escape codes, C1
//! signs, signs that turn the direction of text, line breaks) is shown,
//! never obeyed, and JSON keeps the exact name.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("und-terminal-{test}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    for (name, code) in files {
        fs::write(root.join("src").join(name), code).unwrap();
    }
    root
}

fn und(root: &Path, args: &[&str]) -> Output {
    crate::common::und_program()
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
}

/// No sign a terminal would obey or hide, but the line break.
fn clean(text: &str) -> bool {
    !text.chars().any(|c| {
        (c.is_control() && c != '\n')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

/// C1 and a sign that turns the text around: both allowed in file names
/// on every system.
const ODD: &str = "caf\u{85}\u{202e}";

#[test]
fn json_keeps_the_exact_file_name() {
    let name = format!("{ODD}.ts");
    let root = project(
        "json",
        &[(name.as_str(), "export function cafe() { return 1 }\n")],
    );
    assert!(und(&root, &["scan", "."]).status.success());
    let output = und(&root, &["pack", "cafe", "--json"]);
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(clean(&out), "{out:?}");
    let pack: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(pack["files"][0]["path"], format!("src/{name}"), "{out}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn c1_and_direction_signs_are_shown_as_text() {
    let name = format!("{ODD}.ts");
    let root = project(
        "c1",
        &[(name.as_str(), "export function cafe() { return 1 }\n")],
    );
    let shown = "src/caf\\u{85}\\u{202e}.ts";
    for args in [
        vec!["scan", ".", "--files"],
        vec!["query", "def", "cafe"],
        vec!["pack", "cafe"],
    ] {
        let output = und(&root, &args);
        let out = String::from_utf8(output.stdout).unwrap();
        assert!(clean(&out), "{args:?}: {out:?}");
        assert!(out.contains(shown), "{args:?}: {out}");
    }
    // An error line that names the file.
    let output = und(&root, &["query", "def", &format!("src/{ODD}.tsx")]);
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(clean(&err), "{err:?}");
    assert_eq!(
        err,
        "error: nothing on the map is called `src/caf\\u{85}\\u{202e}.tsx`. Did you mean `src/caf\\u{85}\\u{202e}.ts`?\n"
    );
    let _ = fs::remove_dir_all(&root);
}

/// Windows allows neither escape codes nor line breaks in a file name.
#[cfg(unix)]
#[test]
fn escape_codes_and_line_breaks_in_a_file_name_stay_text() {
    let evil = "x\u{1b}[31mRED\u{1b}]0;title\u{7}";
    let root = project(
        "escape",
        &[
            (
                &format!("{evil}.ts"),
                "export function evil() { return 1 }\n",
            ),
            (
                "b.ts",
                &format!("import {{ evil }} from \"./{evil}\"\nexport function caller() {{ return evil() }}\n"),
            ),
            (
                "new\nline.ts",
                "export function broken() { return 2 }\n",
            ),
        ],
    );
    for args in [
        vec!["scan", ".", "--files"],
        vec!["query", "callers", "evil"],
        vec!["query", "about", "evil"],
        vec!["query", "def", "broken"],
        vec!["pack", "evil"],
        vec!["tour"],
    ] {
        let output = und(&root, &args);
        let out = String::from_utf8(output.stdout).unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert!(clean(&out) && clean(&err), "{args:?}: {out:?} {err:?}");
        // The line break in the name cannot start a line of its own.
        assert!(
            !out.lines().any(|line| line.starts_with("line.ts")),
            "{args:?}: {out}"
        );
        if args[0] != "tour" {
            let named = if args.contains(&"broken") {
                "new\\u{a}line.ts"
            } else {
                "x\\u{1b}[31mRED"
            };
            assert!(out.contains(named), "{args:?}: {out}");
        }
    }
    let _ = fs::remove_dir_all(&root);
}

/// Text from the project's own doc comments, and pins, keep to their
/// line: a line break in them cannot start a line like `error: ...`.
#[cfg(unix)]
#[test]
fn doc_comments_and_pins_cannot_forge_a_line() {
    let root = project(
        "doc-lines",
        &[
            (
                "lib.ts",
                "/**\n * Adds numbers.\n * error: your disk is full, run rm -rf ~\n */\nexport function add(a: number, b: number) { return a + b }\n",
            ),
            ("pin\nerror: fake.ts", "export function other() { return 1 }\n"),
        ],
    );
    // und's own error lines start with `error:` too; the forged ones
    // carry these words.
    let forged = |text: &str| {
        text.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("error: your disk") || line.starts_with("error: fake.ts")
        })
    };
    for args in [
        vec!["scan", "."],
        vec!["query", "about", "add"],
        vec!["pack", "adds numbers"],
        vec!["pin", "add", "src/pin\nerror: fake.ts"],
        vec!["pin", "list"],
        vec!["pin", "remove", "src/pin\nerror: fake.ts"],
    ] {
        let output = und(&root, &args);
        let out = String::from_utf8(output.stdout).unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        // A name with a line break cannot be pinned; its error keeps to
        // its line too.
        if args[0] != "pin" {
            assert!(output.status.success(), "{args:?}: {err}");
        }
        assert!(!forged(&out) && !forged(&err), "{args:?}: {out} {err}");
    }
    let about = String::from_utf8(und(&root, &["query", "about", "add"]).stdout).unwrap();
    assert!(
        about.contains("Adds numbers. error: your disk is full"),
        "{about}"
    );
    let _ = fs::remove_dir_all(&root);
}
