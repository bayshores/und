//! The integration tests of und-core, built as one test program.
//!
//! Cargo builds and links every file directly in `tests/` as a program
//! of its own, and linking is slow on Windows. Each file in this folder is
//! one module of a single program instead, so it is linked once, and its
//! tests run in parallel with all the others.
//!
//! To add tests, put a new file in this folder and name it below. A file
//! put directly in `tests/` still runs, as a program of its own.
//!
//! `tests/agents.rs` stays a program of its own: its tests start the test
//! program again and pick one of its tests by its exact name, which would
//! change inside a module.

mod body_hash;
mod busy_writer;
mod cli_words;
mod commands;
mod enrich;
mod explain;
mod explain_choices;
mod explain_edits;
mod explain_job;
mod explain_recipe;
mod explain_tasks;
mod explain_update;
mod export;
mod fixtures;
mod home;
mod impact;
mod lights;
mod notebooks;
mod own_file;
mod qa_gates;
mod read_only_cache;
mod rehearse;
mod screen_sweep;
mod screens;
mod stop;
mod tour_real_projects;
mod trust;
mod und_files;
mod webapp;
