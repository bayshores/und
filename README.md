<img src="docs/logo.svg" alt="" width="96" />

# und

**An exact map of your codebase, read from the code, so you can explain your own project.**

[![CI](https://github.com/bayshores/und/actions/workflows/ci.yml/badge.svg)](https://github.com/bayshores/und/actions/workflows/ci.yml)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange)](https://www.rust-lang.org/)

und draws an exact map of a codebase, read from the code itself, so you can explain your own project. A code parser finds every file, function and link, so none of them is made up. AI is optional and only adds words, like file descriptions and group names.

It is for people who build with AI coding agents and later find they cannot say how their project works.

![The map of this project's UI code, with one file selected](docs/screenshot.png)

**Quick start:** build und from the source code (steps in [Build it](#build-it)), then run `und serve my-project`. Ready-made downloads come with the first release.

## What it does

- **Map.** Shows the project as its parts (each program, like a web app and its server, then its tests, settings and documents), then folders, then files, then functions. An arrow from A to B means A uses B. Search finds any file, function or class.
- **Tour.** Tells the project as a story, one step at a time. The first steps are whole pages, before any map: what the project is, its parts, and where each program starts. Then it goes on on the map: what happens when someone uses it, what most of the code relies on and how it is checked. It ends with the whole project in one paragraph you can say out loud. A project opens on the first step the first time, and on the map after that.
- **Rehearse.** Asks you questions about your own project, such as "which of these does `Store.open` call?". Every answer is a link the scan found in the code, never a guess.
- **Changes.** Lists what changed since a commit, what else uses the changed code, and which tests to run.

## How it differs from Understand-Anything

und is a rewrite of [Understand-Anything](https://github.com/Egonex-AI/Understand-Anything). That project asks AI agents to read every file. und reads the code itself with [tree-sitter](https://tree-sitter.github.io/), which is a code parser, and uses AI only for optional extras such as file descriptions.

Measured on this repository (103 files) on an Apple Silicon Mac:

| | und |
|---|---|
| First scan | 0.07 seconds, 0 AI tokens |
| Scan after no changes | 0.02 seconds |
| Program size | 11.3 MB, one file, nothing else to install |
| JavaScript in the map page | 47 KB |

Languages: TypeScript, JavaScript, Python, Rust and Go. Other files appear on the map without their functions.

## Build it

There is no download yet, so you build it from the source code. You need [Rust](https://rustup.rs/), [Node.js](https://nodejs.org/) 24 and [pnpm](https://pnpm.io/installation).

1. Download this repository and go into its folder:
   ```sh
   git clone https://github.com/bayshores/und.git
   cd und
   ```
2. Build the map page:
   ```sh
   cd ui && pnpm install && pnpm build && cd ..
   ```
3. Build the program:
   ```sh
   cargo build --release
   ```

The program is now at `target/release/und` (`und.exe` on Windows).

## Use it

Run these in a terminal, with the path of your project in place of `my-project`.

| Command | What happens |
|---|---|
| `und serve my-project` | Scans the project and opens the map in your browser |
| `und rehearse my-project` | Asks 5 questions in the terminal |
| `und diff my-project --since HEAD~1` | Lists what changed since the commit before the last one |
| `und tour my-project` | Prints the tour |
| `und export my-project --format html` | Writes `und-map.html`, one page that works without internet |
| `und export my-project --format svg` | Writes `und-map.svg`, a picture for your README |
| `und export my-project --format mermaid` | Prints a diagram that GitHub draws inside a README |
| `und pack "fix the login redirect" --path my-project` | Lists the files and functions that matter for that task, most relevant first, each with the reason |
| `und trail show last --path my-project` | Lists what a coding agent read, searched and edited in its newest session |
| `und mcp --path my-project` | Lets a coding agent ask the map questions (an MCP server). The agent starts it; you do not run it yourself |

und saves its data in a folder named `.und` inside your project. You can delete that folder at any time; the next scan makes it again.

## Desktop app

The same map in its own window, written in Rust with [GPUI](https://www.gpui.rs/). It has four tabs: Map, Story, Quiz and Changes.

1. On Linux, install the window libraries first:
   ```sh
   sudo apt-get install libfontconfig1-dev libfreetype6-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libvulkan-dev pkg-config
   ```
   macOS and Windows need nothing extra.
2. Build and open the app, with the path of your project at the end:
   ```sh
   cargo run --release -p und-app-gpui -- my-project
   ```

The first build takes several minutes. The program is then at `target/release/und-gpui` (`und-gpui.exe` on Windows). Without a project path, the app opens on a Welcome screen where you pick a folder.

## Claude Code plugin

The `plugin/` folder is a [Claude Code](https://claude.com/claude-code) plugin. It adds skills that let Claude answer questions from the map instead of re-reading your files, and write the optional descriptions. A comment at the top of a file is used as its description for free. Claude writes one only for files that have no such comment, and `und enrich-plan` shows the cost before anything is spent. For this repository that is 1 AI call of about 319 tokens, for 2 files.

The plugin's launcher downloads the `und` program from a release. No release exists yet, so for now set the environment variable `UND_BIN` to the path of the `und` you built.

## Use it from a coding agent

`und mcp` lets a coding agent ask the map questions directly, through MCP (the Model Context Protocol): where something is defined, what calls it, what a file imports, and what a change affects. Every answer is read from the code, with file and line.

At the start of a task an agent knows no names yet. For that there is `pack`: the agent gives the task in plain words and gets the few files and functions that matter, most relevant first, each with the reason it is listed, its lines and its signature. The ranking uses only the map: the words of the task are matched against names, paths and code comments, and the links between files carry the score to the files next to a match. The same task on the same files always gives the same list. You can run it yourself:

```sh
und pack "fix the login redirect" --path my-project
```

- **Claude Code with the plugin:** nothing to do. The plugin starts `und mcp` by itself.
- **Claude Code without the plugin:** run this once inside your project:
  ```sh
  claude mcp add --transport stdio und -- und mcp
  ```
- **Other agents** (Cursor, Codex, and others that read an MCP settings file): add a server named `und` with the command `und` and the arguments `mcp --path /path/to/your/project`.

`und` must be on your `PATH` for these commands, or use the full path of the program you built.

An agent uses a tool it knows about. `und agents-note` shows a short note about the map for your project's `AGENTS.md` or `CLAUDE.md`; `und agents-note --write` adds it, once.

## See what your agent did

A coding agent reads, searches and edits many files while you do something else. und can keep a record of that, the trail, so you can see afterwards where the agent was.

- **Claude Code with the plugin:** nothing to do. The plugin records each file the agent reads, each search and each edit.
- **Any agent that uses `und mcp`:** each question the agent asks the map is recorded.

```sh
und trail show --path my-project        # the sessions, newest first
und trail show last --path my-project   # the newest session, event by event
```

**Live, in the desktop app:** open the project in the app while the agent works. On the Map and Changes tabs, the block of a file gets a sign within a second: "Agent read this", "Agent searched here" or "Agent edited this", each with its own shape. The sign goes away after 10 seconds. Beside the map, a short list says what the agent did last, newest first. When the agent makes a new file, it gets a block.

What is recorded: the time, the kind of event (read, search, edit, question to the map, prompt sent, session started or ended), the path of the file, and the words of a search. What is never recorded: what is inside a file, and the text of your prompts.

The trail is the file `.und/trail.db` inside your project. It never leaves your computer, and git ignores the `.und` folder. Nothing is recorded for a project that has no `.und` folder, so und does not appear in projects you never used it on. To delete the trail, run `und trail clear --path my-project` or delete the file.



| Folder | What is in it |
|---|---|
| `crates/core` | Scanning, linking, the database, the map layout, tours, questions |
| `crates/cli` | The `und` program |
| `crates/server` | The small web server that shows the map |
| `crates/app-gpui` | The desktop app |
| `crates/app` | The old desktop app, to be removed ([#40](https://github.com/bayshores/und/issues/40)) |
| `ui` | The map page (Preact and TypeScript) |
| `plugin` | The Claude Code plugin |
| `fixtures` | Tiny sample projects used by the tests |

Run the tests with `cargo test`.

## Get help or take part

- Found a bug or want a feature: [open an issue](https://github.com/bayshores/und/issues).
- Questions and ideas: [Discussions](https://github.com/bayshores/und/discussions).
- Want to help: read [CONTRIBUTING.md](CONTRIBUTING.md) and look at the issues labeled [good first issue](https://github.com/bayshores/und/labels/good%20first%20issue).
- Found a security problem: see [SECURITY.md](SECURITY.md). Please do not open a public issue for it.

## Credits and license

Copyright (C) 2026 bayshores.

und is free software under the GNU Affero General Public License, version 3. You may use, change and share it. If you share a changed version, or let people use one over a network, you must give them its source code under the same license. It comes with no warranty. The full text is in [LICENSE](LICENSE).

Some logic is ported from Understand-Anything, which is MIT licensed. The text is set in IBM Plex Sans, under the SIL Open Font License. Details are in [NOTICE](NOTICE).
