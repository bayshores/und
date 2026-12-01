//! Runs before the server crate is compiled.
//!
//! The web UI is built separately (`cd ui && pnpm build`) into `ui/dist`,
//! and that folder is packed into the program. If nobody has built the UI
//! yet, this writes a placeholder page so that `cargo build` still works.
//!
//! The crate published on crates.io cannot reach `ui/dist`, because it
//! only holds its own folder. Before publishing, the built UI is copied
//! into `crates/server/ui-dist` (see `.github/workflows/packages.yml`),
//! and that copy is used when it exists.

use std::path::Path;

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let copy = manifest.join("ui-dist");
    let dist = if copy.join("index.html").exists() {
        copy
    } else {
        manifest.join("../../ui/dist")
    };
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
    let dist = dist
        .canonicalize()
        .expect("could not find the web UI folder");
    // `src/lib.rs` reads this name to find the folder to pack.
    println!("cargo:rustc-env=UND_UI_DIST={}", dist.display());
    println!("cargo:rerun-if-changed=ui-dist");
    println!("cargo:rerun-if-changed=../../ui/dist");
}
