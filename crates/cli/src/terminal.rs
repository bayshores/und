//! Text that is safe to print to a terminal.
//!
//! A project's file names and code come from whoever made the project,
//! and a file name may hold terminal escape codes: colors, a new window
//! title, or with some terminals a write to the clipboard. The macros
//! `println!`, `print!`, `eprintln!` and `eprint!` at the top of `main.rs`
//! send every text und prints through `safe` first.

use std::borrow::Cow;

/// `text` with every control sign but the line break and the tab
/// replaced by `�`, so the terminal shows it instead of obeying it.
/// JSON that und prints holds no such sign (serde writes them as
/// `\u001b`), so it passes unchanged.
pub fn safe(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_unsafe) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.chars()
            .map(|c| if is_unsafe(c) { '\u{FFFD}' } else { c })
            .collect(),
    )
}

/// The C0 and C1 control signs and DEL, but not `\n` and `\t`.
fn is_unsafe(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || ('\u{80}'..='\u{9f}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::safe;

    #[test]
    fn escape_codes_are_shown_not_obeyed() {
        assert_eq!(
            safe("src/x\u{1b}[31mRED\u{1b}[0m.ts"),
            "src/x\u{FFFD}[31mRED\u{FFFD}[0m.ts"
        );
        assert_eq!(
            safe("a\rb\u{7}c\u{7f}d\u{9b}e"),
            "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}e"
        );
        assert_eq!(safe("one\n\ttwo ünïcødé 日本"), "one\n\ttwo ünïcødé 日本");
        assert_eq!(
            safe(r#"{"name":"x\u001b[31m"}"#),
            r#"{"name":"x\u001b[31m"}"#
        );
    }
}
