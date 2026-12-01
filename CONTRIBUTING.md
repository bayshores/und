# Working on und

Thank you for helping. This page says how to build und, how to check your
change, and how work is planned.

## Plan the work in an issue first

All work is planned and tracked in this repo's GitHub issues:

1. Look for an issue that covers your idea: `gh issue list --search "<a few words>"`.
2. No issue yet: open one. Say what should change and why.
3. The issue is assigned to someone else: comment on it instead of starting.
4. Take the issue by assigning it to yourself.

New here? The issues labeled
[good first issue](https://github.com/bayshores/und/labels/good%20first%20issue)
are small and say where to start.

The full rules, for people and for their coding agents, are in
[AGENTS.md](AGENTS.md).

## Build it

You need [Rust](https://rustup.rs/), [Node.js](https://nodejs.org/) 24 and
[pnpm](https://pnpm.io/installation).

```sh
cd ui && pnpm install && pnpm build && cd ..   # the map page
cargo build                                    # the und program
cargo run -p und-app-gpui -- path/to/project   # the desktop app
```

The desktop app needs extra libraries on Linux. The list is in the README,
under "Desktop app".

## Check your change

Run these before you open a pull request. GitHub runs the same checks on
every push.

```sh
cargo fmt --all --check
cargo clippy -- -D warnings
cargo test
```

For a change to the desktop app, also run
`cargo clippy -p und-app-gpui -- -D warnings`.

## Branches, commits and pull requests

- Start the branch name with the issue number, for example `42-overview-page`.
- End each commit message with a line that names the issue: `Part of #42`.
- Open the pull request into `main`, and write `Closes #42` in its
  description, so merging it closes the issue.
- One pull request per issue where you can.

## License

und is under the GNU Affero General Public License, version 3. By sending
a change, you agree that it is shared under the same license.
