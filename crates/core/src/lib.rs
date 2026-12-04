//! und-core: scans a codebase and builds a graph of its files, functions,
//! classes and how they connect. It makes no AI calls.
//!
//! The steps of a scan, in order:
//! 1. `walk`     find the files
//! 2. `extract`  read facts out of each changed file (tree-sitter)
//! 3. `resolve`  link the facts of all files into one graph
//! 4. `store`    save the facts and the graph in `.und/graph.db`
//!
//! For showing the result: `parts` splits the project into its programs,
//! found from their manifests (`manifest`), and its tests and documents.
//! `view` cuts the graph into small pictures, `layout` places their nodes.
//! `requests` lists the requests a web app sends to its server, and
//! `layout_parts` lays them out as two grounds with a bridge per request.
//! `commands` finds the code that runs each command of a command-line tool.
//! `impact` lists what changed since a commit and what uses it.
//! `pack` lists the files that matter for a task given in plain words.
//! `trail` records what a coding agent read, searched and edited.
//! `enrich` is the only place AI comes in: it prepares short work lists
//! for descriptions and stores the answers.

pub mod agent_status;
pub mod agents;
pub mod body_hash;
pub mod catchup;
pub mod commands;
pub mod enrich;
pub mod explain;
pub mod export;
pub mod extract;
pub mod find_words;
pub mod home;
pub mod impact;
pub mod json_order;
pub mod lang;
pub mod layout;
pub mod layout_building;
pub mod layout_commands;
pub mod layout_features;
pub mod layout_islands;
pub mod layout_parts;
pub mod layout_stack;
pub mod layout_territory;
pub mod lights;
pub mod manifest;
pub mod model;
pub mod name_match;
pub mod overview;
pub mod pack;
pub mod parts;
pub mod path_text;
pub mod pins;
pub mod plain;
pub mod project_file;
pub mod rehearse;
pub mod request_chain;
pub mod requests;
pub mod resolve;
pub mod route;
pub mod scan;
pub mod screen_sweep;
pub mod screens;
pub mod store;
pub mod tour;
pub mod trail;
pub mod trust;
pub mod und_folder;
pub mod view;
pub mod voice;
pub mod walk;
pub mod work_lock;

pub use scan::{
    scan, scan_until_stopped, scan_with_progress, scan_with_unlinked, ScanOptions, ScanProgress,
    ScanReport, ScanStopped,
};
pub use store::MapLocation;
pub use work_lock::{other_process_working, WorkingLock};
