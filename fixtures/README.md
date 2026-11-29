# Fixtures

Tiny sample projects, one per supported language. `cargo test` scans each one and fails if the share of imports and calls that get linked drops below the minimum written in `crates/core/tests/fixtures.rs`.

`webapp/` is a web app and the server it talks to, in two languages. `crates/core/tests/webapp.rs` checks that the app's requests are linked to the server code that answers them, and that the map splits it into those two programs.
