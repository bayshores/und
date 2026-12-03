//! Text that is safe to print to a terminal.
//!
//! A project's file names and code come from whoever made the project.
//! A file name may hold terminal escape codes (colors, a new window
//! title, with some terminals a write to the clipboard), signs that turn
//! the direction of text or are invisible, or a line break that makes a
//! name look like a line of und's own output.
//!
//! - The macros `println!`, `print!`, `eprintln!` and `eprint!` at the top
//!   of `main.rs` send every text und prints through `safe`.
//! - A name or path put into a line of text goes through `name` first, so
//!   a line break or tab inside it cannot start a line of its own.
//! - JSON goes through `json_text`, which writes such signs as JSON
//!   escapes: the values stay exactly the same for a program that reads
//!   them, and the terminal gets none of the signs.

use std::borrow::Cow;

/// A sign a terminal obeys or hides instead of showing: the C0 and C1
/// control signs and DEL, and the signs that change the direction of
/// text or have no width (the same set `und_core`'s `strip_controls`
/// removes).
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}'
                | '\u{feff}'
        )
}

/// `c` as text a person can read and copy: `\u{1b}`.
fn visible(c: char) -> String {
    format!("\\u{{{:x}}}", c as u32)
}

fn replaced(text: &str, hide: impl Fn(char) -> bool, by: impl Fn(char) -> String) -> Cow<'_, str> {
    if !text.chars().any(&hide) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if hide(c) {
            out.push_str(&by(c));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Text to print: every hidden sign but the line break and the tab is
/// written as `\u{1b}`, so the terminal shows it instead of obeying it.
pub fn safe(text: &str) -> Cow<'_, str> {
    replaced(text, |c| is_hidden(c) && c != '\n' && c != '\t', visible)
}

/// A name or path for one line of text: also its line breaks and tabs
/// are written as `\u{a}` and `\u{9}`.
pub fn name(text: &str) -> Cow<'_, str> {
    replaced(text, is_hidden, visible)
}

/// JSON for the terminal: the hidden signs serde_json writes as they are
/// (DEL, the C1 signs, the direction and invisible signs) become JSON
/// escapes like `\u0085`. They can only stand inside a string, so the
/// values are exactly the same.
pub fn json_text(json: &str) -> Cow<'_, str> {
    replaced(
        json,
        |c| is_hidden(c) && c != '\n',
        |c| format!("\\u{:04x}", c as u32),
    )
}

#[cfg(test)]
mod tests {
    use super::{json_text, name, safe};

    #[test]
    fn hidden_signs_are_shown_not_obeyed() {
        assert_eq!(
            safe("src/x\u{1b}[31mRED\u{1b}[0m.ts"),
            "src/x\\u{1b}[31mRED\\u{1b}[0m.ts"
        );
        assert_eq!(
            safe("a\rb\u{7}c\u{7f}d\u{85}e\u{9b}f"),
            "a\\u{d}b\\u{7}c\\u{7f}d\\u{85}e\\u{9b}f"
        );
        assert_eq!(
            safe("evil\u{202e}gpj.ts \u{200b}\u{2066}\u{61c}"),
            "evil\\u{202e}gpj.ts \\u{200b}\\u{2066}\\u{61c}"
        );
        assert_eq!(safe("one\n\ttwo ünïcødé 日本"), "one\n\ttwo ünïcødé 日本");
    }

    #[test]
    fn a_name_keeps_to_its_line() {
        assert_eq!(name("new\nline\t.ts"), "new\\u{a}line\\u{9}.ts");
        assert_eq!(name("src/plain.ts"), "src/plain.ts");
    }

    #[test]
    fn json_keeps_its_values() {
        let value = serde_json::json!({ "path": "src/caf\u{85}\u{7f}\u{202e}\u{1b}.ts\n" });
        let raw = serde_json::to_string_pretty(&value).unwrap();
        let text = json_text(&raw);
        assert!(!text
            .chars()
            .any(|c| c.is_control() && c != '\n' || c == '\u{202e}'));
        let back: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back, value);
        assert_eq!(safe(&text), text);
    }
}
