//! The integration tests of und-cli, built as one test program.
//!
//! Cargo builds and links every file directly in `tests/` as a program
//! of its own, and linking is slow on Windows. Each file in this folder is
//! one module of a single program instead, so it is linked once, and its
//! tests run in parallel with all the others.
//!
//! To add tests, put a new file in this folder and name it below. A file
//! put directly in `tests/` still runs, as a program of its own.

mod agents_note;
mod broken_map;
mod closed_pipe;
mod common;
mod error_sentences;
mod explain;
mod explain_edits;
mod foreign_map;
mod foreign_und_files;
mod read_only_map;
mod rough_edges;
mod screenshots;
mod terminal_safe;
mod understood_private;
