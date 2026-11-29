//! und-core: scans a codebase and builds a graph of its files, functions,
//! classes and how they connect. It makes no AI calls.
//!
//! The steps of a scan, in order:
//! 1. `walk`     find the files
//! 2. `extract`  read facts out of each changed file (tree-sitter)
//! 3. `resolve`  link the facts of all files into one graph
//! 4. `store`    save the facts and the graph in `.und/graph.db`
//!
//! For showing the result: `layers` sorts files into architecture layers,
//! `view` cuts the graph into small pictures, `layout` places their nodes.
//! `impact` lists what changed since a commit and what uses it.
//! `enrich` is the only place AI comes in: it prepares short work lists
//! for descriptions and stores the answers.

pub mod enrich;
pub mod export;
pub mod extract;
pub mod impact;
pub mod lang;
pub mod layers;
pub mod layout;
pub mod model;
pub mod rehearse;
pub mod resolve;
pub mod route;
pub mod scan;
pub mod store;
pub mod tour;
pub mod view;
pub mod walk;

pub use scan::{scan, ScanOptions, ScanReport};
