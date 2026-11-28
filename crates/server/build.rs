//! Runs before the server crate is compiled.
//!
//! The web UI is built separately (`cd ui && pnpm build`) into `ui/dist`,
//! and that folder is packed into the program. If nobody has built the UI
//! yet, this writes a placeholder page so that `cargo build` still works.

use std::path::Path;

fn main() {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dist");
    let index = dist.join("index.html");
    if !index.exists() {
        std::fs::create_dir_all(&dist).expect("could not create ui/dist");
        std::fs::write(
            &index,
            "<!doctype html><meta charset=\"utf-8\"><title>und</title>\
             <body style=\"font-family: system-ui; padding: 2rem\">\
             <h1>The web UI has not been built yet</h1>\
             <p>Run <code>pnpm install</code> and <code>pnpm build</code> in the \
             <code>ui</code> folder, then build this program again.</p>",
        )
        .expect("could not write the placeholder page");
    }
    println!("cargo:rerun-if-changed=../../ui/dist");
}
