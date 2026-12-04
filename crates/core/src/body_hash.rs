//! A hash of each function's and class's own lines, kept by the scan, so
//! that a later look can tell which function's code changed and which
//! did not, also when the file around it changed.
//!
//! What goes into the hash:
//! - The lines from the definition's first to its last line, as the
//!   extractor gives them, as text. Line endings are made the same: a file
//!   saved with CRLF gives the same hash as the same file with LF.
//! - Not the line numbers. A function that moves down because a line was
//!   added above it keeps its hash.
//! - Not the lines of a definition inside it. A method does not change the
//!   hash of its class, and a function inside a function does not change
//!   the hash of the outer one. Each has its own.
//! - Not the comment written directly above it: it is not among the lines
//!   the extractor gives, and a comment is not the code. (A comment inside
//!   the function is part of it.)
//!
//! The hash is kept in `Node::body_hash`. `None` means not known.

use std::borrow::Cow;

use crate::model::Def;

/// How many hex characters of the hash are kept: 128 bits.
const HASH_CHARS: usize = 32;

/// The hash of the own lines of each definition in `defs`, in the same
/// order, for the file whose text is `source`. `None` for a definition
/// whose lines are not in the file.
pub fn body_hashes(source: &str, defs: &[Def]) -> Vec<Option<String>> {
    // Line endings made the same: a `\r` before a `\n` is dropped, as the
    // line numbers of the extractors count only `\n`.
    let text: Cow<str> = if source.contains('\r') {
        Cow::Owned(source.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(source)
    };
    let lines = Lines::of(&text);
    // The ranges of the definitions directly inside each definition, in
    // order of their first line.
    let mut inside: Vec<Vec<(u32, u32)>> = vec![Vec::new(); defs.len()];
    for def in defs {
        if let Some(parent) = def.parent.filter(|&parent| parent < defs.len()) {
            inside[parent].push((def.start_line, def.end_line));
        }
    }
    for ranges in &mut inside {
        ranges.sort_unstable();
    }
    defs.iter()
        .zip(&inside)
        .map(|(def, inside)| hash_of(&lines, def.start_line, def.end_line, inside))
        .collect()
}

/// Where each line of a text starts, so that a run of lines is one slice.
struct Lines<'a> {
    text: &'a str,
    /// The byte where each line starts, and then the end of the text.
    starts: Vec<usize>,
    count: usize,
}

impl<'a> Lines<'a> {
    fn of(text: &'a str) -> Lines<'a> {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        // A text that ends with a line break has no line after it.
        let count = if text.is_empty() {
            0
        } else if text.ends_with('\n') {
            starts.len() - 1
        } else {
            starts.len()
        };
        Lines {
            text,
            starts,
            count,
        }
    }

    /// The lines `first` to `last` (1-based, both there), without the
    /// line break after the last one.
    fn run(&self, first: usize, last: usize) -> &'a str {
        let end = match self.starts.get(last) {
            Some(&next) => next - 1,
            None => self.text.len(),
        };
        &self.text[self.starts[first - 1]..end]
    }
}

fn hash_of(lines: &Lines, start: u32, end: u32, inside: &[(u32, u32)]) -> Option<String> {
    if start == 0 || end < start || start as usize > lines.count {
        return None;
    }
    let (start, end) = (start as usize, (end as usize).min(lines.count));
    let mut hasher = blake3::Hasher::new();
    // The lines between the definitions inside this one, each run hashed
    // in one piece with a line break after it.
    let mut first = start;
    for &(inner_first, inner_last) in inside {
        let (inner_first, inner_last) = (inner_first as usize, inner_last as usize);
        if inner_last < first {
            continue;
        }
        if inner_first > end {
            break;
        }
        if inner_first > first {
            hasher.update(lines.run(first, inner_first - 1).as_bytes());
            hasher.update(b"\n");
        }
        first = first.max(inner_last + 1);
    }
    if first <= end {
        hasher.update(lines.run(first, end).as_bytes());
        hasher.update(b"\n");
    }
    Some(hasher.finalize().to_hex()[..HASH_CHARS].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DefKind;

    fn def(name: &str, start: u32, end: u32, parent: Option<usize>) -> Def {
        Def {
            name: name.to_string(),
            kind: DefKind::Function,
            parent,
            start_line: start,
            end_line: end,
            exported: false,
            default_export: false,
            signature: String::new(),
            doc: None,
            owner: None,
            returns: None,
            stage: None,
        }
    }

    const CODE: &str =
        "// a comment\nfunction a() {\n  return 1;\n}\nfunction b() {\n  return 2;\n}\n";

    fn defs() -> Vec<Def> {
        vec![def("a", 2, 4, None), def("b", 5, 7, None)]
    }

    #[test]
    fn a_line_added_above_moves_a_function_and_keeps_its_hash() {
        let before = body_hashes(CODE, &defs());
        let moved = format!("// one\n// two\n{CODE}");
        let after = body_hashes(&moved, &[def("a", 4, 6, None), def("b", 7, 9, None)]);
        assert_eq!(before, after);
        assert!(before.iter().all(Option::is_some));
        assert_ne!(before[0], before[1]);
    }

    #[test]
    fn changing_one_body_changes_only_its_hash() {
        let before = body_hashes(CODE, &defs());
        let edited = CODE.replace("return 2;", "return 3;");
        let after = body_hashes(&edited, &defs());
        assert_eq!(before[0], after[0]);
        assert_ne!(before[1], after[1]);
    }

    #[test]
    fn the_comment_above_is_not_part_of_the_hash() {
        let before = body_hashes(CODE, &defs());
        let edited = CODE.replace("// a comment", "// another comment");
        assert_eq!(body_hashes(&edited, &defs()), before);
    }

    #[test]
    fn line_endings_do_not_change_the_hash() {
        let crlf = CODE.replace('\n', "\r\n");
        assert_eq!(body_hashes(&crlf, &defs()), body_hashes(CODE, &defs()));
    }

    #[test]
    fn an_inner_definition_has_its_own_hash_and_is_not_in_the_outer_one() {
        let code = "class A {\n  one() {\n    return 1;\n  }\n  two() {\n    return 2;\n  }\n}\n";
        let defs = vec![
            def("A", 1, 8, None),
            def("one", 2, 4, Some(0)),
            def("two", 5, 7, Some(0)),
        ];
        let before = body_hashes(code, &defs);
        let edited = code.replace("return 2;", "return 3;");
        let after = body_hashes(&edited, &defs);
        assert_eq!(before[0], after[0], "the class did not change");
        assert_eq!(before[1], after[1]);
        assert_ne!(before[2], after[2]);
        // A change in the class's own lines changes only its hash.
        let renamed = code.replace("class A", "class B");
        let after = body_hashes(&renamed, &defs);
        assert_ne!(before[0], after[0]);
        assert_eq!(before[1], after[1]);
    }

    #[test]
    fn a_last_line_without_a_line_break_hashes_like_one_with_it() {
        let with = "function a() {\n  return 1;\n}\n";
        let without = "function a() {\n  return 1;\n}";
        let defs = vec![def("a", 1, 3, None)];
        assert!(body_hashes(without, &defs)[0].is_some());
        assert_eq!(body_hashes(with, &defs), body_hashes(without, &defs));
        assert_eq!(body_hashes("", &defs), [None]);
    }

    #[test]
    fn lines_that_are_not_in_the_file_give_no_hash() {
        let defs = vec![
            def("a", 2, 4, None),
            def("z", 50, 60, None),
            def("y", 0, 3, None),
        ];
        let hashes = body_hashes(CODE, &defs);
        assert!(hashes[0].is_some());
        assert_eq!(hashes[1], None);
        assert_eq!(hashes[2], None);
    }
}
