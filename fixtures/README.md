# Fixtures

Tiny sample projects, one per supported language. `cargo test` scans each one and fails if the share of imports and calls that get linked drops below the minimum written in `crates/core/tests/fixtures.rs`.

`webapp/` is a web app and the server it talks to, in two languages. `crates/core/tests/webapp.rs` checks that the app's requests are linked to the server code that answers them, and that the map splits it into those two programs. Its `index.html` is code whose structure und does not read yet; the same test file checks that the scan report and the overview count it the same way.

`cli-rust/` and `cli-python/` are command-line tools. `crates/core/tests/all/commands.rs` checks that each command is found with the function that runs it, and that a command whose name is made at run time is left out and counted.

`cli-typescript/` and `cli-go/` are the same for commander, yargs and cobra.

`cli-go-files/` is a cobra tool laid out the way `cobra-cli` makes one: each command in its own file of package `cmd`, added in `init` to a command of another file. The same test checks that the commands are put together across the files of the package.
