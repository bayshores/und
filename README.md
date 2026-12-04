<div align="center">

<img src="docs/social-preview.png" alt="und: an exact map of your codebase, read from the code" width="100%" />

<p>An exact map of your codebase, read from the code, so you can explain your own project.</p>

<p>
  <a href="https://github.com/bayshores/und/actions/workflows/ci.yml"><img src="https://github.com/bayshores/und/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-1f2328?labelColor=0a0b0e" alt="License: AGPL-3.0" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/built%20with-Rust-1f2328?labelColor=0a0b0e&logo=rust" alt="Built with Rust" /></a>
</p>

<p>Early alpha (v0.2). und works, and parts of it will still change. If something breaks, <a href="https://github.com/bayshores/und/issues/new">open an issue</a>.</p>

<p>
  <a href="#download-it">Download</a>,
  <a href="#build-from-source">Build from source</a>,
  <a href="#commands">Commands</a>,
  <a href="#use-it-from-a-coding-agent">For coding agents</a>,
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

<br />

<img src="docs/app-picture.png" alt="The Map tab of the und desktop app showing und's own code, with a row of blue blocks for commands like und scan and und explain joined by light beams to brown blocks for library files" width="100%" />

<sub>und's own code in the desktop app. Each sign is a CLI command, and each beam leads to the library files the command uses.</sub>

</div>

<br />

## Why und

You build a project with AI coding agents, and the project works. Then someone asks how it works, and you can't explain it.

und parses your code with [tree-sitter](https://tree-sitter.github.io/) and maps every file, function, import, request, and command. Everything on the map comes straight from the code, so nothing is made up. If you want, your own coding agent can also group the code into features and walk through how each one works, without needing an API key inside und. und checks every function and request in the agent's answer against the code, and it drops anything that doesn't exist.

## What it does

<table>
  <tr>
    <td width="40%" valign="top">
      <h3>The map</h3>
      <p>The Map tab draws your project by its parts. A web app and its server show up as two areas connected by bridges for requests like <code>GET /users</code>, while a command-line tool shows up as a row of commands. Other projects show up as a building with one floor per job.</p>
      <p>Click any block, or press "Show code", to open its code at the bottom of the window.</p>
    </td>
    <td width="60%"><img src="docs/app-code.png" alt="The map of full-stack-fastapi-template showing blue blocks for the web app and brown blocks for the server, joined by request bridges like GET /users, with the EditUser block selected and its code open at the bottom" /></td>
  </tr>
  <tr>
    <td width="40%" valign="top">
      <h3>See what happens</h3>
      <p>Click a bridge, a command, or "See what happens" to follow a flow one function at a time, from the frontend click to the server code that answers it. A sentence at the top explains each step, and the bottom panel shows the code. Use Back, Next, or the arrow keys to move between steps.</p>
    </td>
    <td width="60%"><img src="docs/app-walk.png" alt="A step-by-step walk through a sample web app showing numbered blocks, the lit POST /scans bridge, an explanation at the top, and the postJson code at the bottom" /></td>
  </tr>
  <tr>
    <td width="40%" valign="top">
      <h3>What it does, in your agent's words</h3>
      <p>Click "Explain this project" or "What it does" to have your coding agent group your code into features and write a walkthrough for each one. und tells you which agent will run and roughly how many tokens it will use before starting.</p>
      <p>You can view features as strips, islands, or a building. You can also rename, hide, or reorganize features, and your edits stay when the agent runs again.</p>
    </td>
    <td width="60%"><img src="docs/app-features.png" alt="The feature map of a sample project showing three feature strips named uploading a video, looking at past scans, and keeping scans on the server" /></td>
  </tr>
  <tr>
    <td width="40%" valign="top">
      <h3>Project start screen</h3>
      <p>When you open a project, the app asks whether you want to explain the project, see what changed, or change something. If you pick "Change something", type what you want to do, and und highlights the matching code. You can also click "Just the map" to skip the start screen.</p>
    </td>
    <td width="60%"><img src="docs/app-start.png" alt="The project start screen with options to explain the project, show what changed, or change something" /></td>
  </tr>
</table>

The desktop app also includes Story, Quiz, and Changes tabs:

- Story walks through the project in six short steps and ends with a short summary you can say out loud.
- Quiz asks questions about your codebase, and every answer comes from links the parser found in the code.
- Changes lists what changed since a commit, what else uses the changed code, and which tests to run.

## Speed and languages

und is a rewrite of [Understand-Anything](https://github.com/Egonex-AI/Understand-Anything). Understand-Anything asks AI agents to read every file, while und parses the code directly.

Measured on the und repo (383 files, 284 code files) on an Apple Silicon Mac:

| | und |
|---|---|
| First scan | 0.3 seconds |
| Scan again with no changes | 0.01 seconds |
| Program size | 15 MB, single binary |

Supported languages are TypeScript, JavaScript, Python, Rust, and Go. Other files still appear on the map without their functions.

## Download it

All builds and checksums (`SHA256SUMS`) are on the [releases page](https://github.com/bayshores/und/releases) (current: [v0.2.1](https://github.com/bayshores/und/releases/tag/v0.2.1)).

### Claude Code plugin

In Claude Code, add the marketplace and install the plugin:

```
/plugin marketplace add bayshores/und
/plugin install und@und
```

The plugin downloads `und` automatically the first time a skill needs it. If you built `und` yourself, set `UND_BIN` to its path.

### Desktop app and CLI

You can use the desktop app and the command-line program together or on their own.

| OS | Desktop app | CLI |
|---|---|---|
| Mac (Apple Silicon or Intel) | [Download for Mac (.dmg)](https://github.com/bayshores/und/releases/download/v0.2.1/und_0.2.1_universal.dmg) | [Apple Silicon](https://github.com/bayshores/und/releases/download/v0.2.1/und-aarch64-apple-darwin), [Intel](https://github.com/bayshores/und/releases/download/v0.2.1/und-x86_64-apple-darwin) |
| Windows (64-bit) | [Download for Windows (.msi)](https://github.com/bayshores/und/releases/download/v0.2.1/und-gpui_0.2.1_x64_en-US.msi) | [Windows x64 (.exe)](https://github.com/bayshores/und/releases/download/v0.2.1/und-x86_64-pc-windows-msvc.exe) |
| Linux (x64) | [Ubuntu / Debian (.deb)](https://github.com/bayshores/und/releases/download/v0.2.1/und-gpui_0.2.1_amd64.deb), [AppImage](https://github.com/bayshores/und/releases/download/v0.2.1/und-gpui_0.2.1_x86_64.AppImage) | [x64](https://github.com/bayshores/und/releases/download/v0.2.1/und-x86_64-unknown-linux-gnu), [arm64](https://github.com/bayshores/und/releases/download/v0.2.1/und-aarch64-unknown-linux-gnu) |

The Mac app is signed and notarized. The Windows `.msi` isn't signed yet, so click "More info" and then "Run anyway" if SmartScreen shows up. On Linux, install the `.deb` with `sudo apt install ./und-gpui_0.2.1_amd64.deb`, or run `chmod +x` on the `.AppImage`. From v0.2.1 onward, the desktop app checks for updates on its own, and you can change update settings with Cmd+, (or Ctrl+, on Windows and Linux).

To install the CLI from a terminal:

```sh
# Mac and Linux
curl -fsSL https://raw.githubusercontent.com/bayshores/und/main/scripts/install.sh | sh

# Homebrew (Mac and Linux)
brew install bayshores/und/und

# cargo-binstall
cargo binstall und-cli
```

On Windows PowerShell:

```powershell
irm https://raw.githubusercontent.com/bayshores/und/main/scripts/install.ps1 | iex
```

Scan a project to try it:

```sh
und scan my-project
```

## Build from source

You need [Rust](https://rustup.rs/) to build und yourself.

```sh
git clone https://github.com/bayshores/und.git
cd und
cargo build --release
```

The CLI binary is written to `target/release/und` (`und.exe` on Windows).

The desktop app is written in Rust with [GPUI](https://www.gpui.rs/). Build and launch it with:

```sh
cargo run --release -p und-app-gpui -- my-project
```

<details>
<summary>Linux build dependencies for the desktop app</summary>

```sh
sudo apt-get install libfontconfig1-dev libfreetype6-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libvulkan-dev libasound2-dev pkg-config
```

</details>

Run the desktop app without a project path to see your recent projects. Press Cmd+K (or Ctrl+K) to find a file, and press Cmd+, (or Ctrl+,) to open settings.

## Commands

Replace `my-project` with the path to your project.

| Command | What it does |
|---|---|
| `und scan my-project` | Scans the project and updates only changed files on later runs |
| `und quiz my-project` | Asks 5 questions about your codebase in the terminal (`und rehearse` also works) |
| `und changes my-project --since HEAD~1` | Lists changed files, callers affected by the change, and tests to run (`und diff` also works) |
| `und tour my-project` | Prints the guided tour |
| `und explain my-project --run` | Has your coding agent group features and write walkthroughs (`--update` refreshes only changed features) |
| `und export my-project --format svg` | Writes `und-map.svg` for a README (`--format mermaid` prints a Mermaid diagram) |
| `und query callers loginRedirect --path my-project` | Lists callers of a function (also supports `def`, `callees`, `imports`, `importers`, and `about`) |
| `und pack "fix the login redirect" --path my-project` | Ranks the files and functions most relevant to a task |
| `und pin add src/auth/login.ts --path my-project` | Pins a file or folder so `und pack` always puts it first |
| `und trail show last --path my-project` | Shows what a coding agent read, searched, and edited in its last session |
| `und mcp --path my-project` | Runs the MCP server for a coding agent |

und stores its database, notes, pins, and trail inside `.und/` in your project folder. You can delete `.und/` anytime to start fresh.

## Use it from a coding agent

`und mcp` lets a coding agent query the map directly through MCP (Model Context Protocol) for definitions, callers, imports, and change impact. When an agent doesn't know file names yet, `und pack` takes a task in plain English and returns the most relevant files and functions with line numbers and signatures. In [our benchmark](docs/measure-pack-against-search.md), `und` cut token use in half on lookups that take several steps, while lookups that take one search used slightly more tokens.

| Agent | Setup |
|---|---|
| Claude Code with the plugin | Already configured. The plugin starts `und mcp` automatically. |
| Claude Code without the plugin | Run `claude mcp add --transport stdio und -- und mcp` inside your project. |
| Cursor, Codex, and other MCP agents | Add a server named `und` running `und mcp --path /path/to/your/project`. |

Make sure `und` is on your `PATH`, or pass the full path to the binary. Run `und agents-note --write` to add a short note to `AGENTS.md` or `CLAUDE.md` so your agent knows to use `und`.

If you already know where a task starts, pin a file or folder with `und pin add` (or press P in the desktop app), and `und pack` puts it at the top of its list. In Claude Code, you can also run `/config` and turn on "Add und's file list to each prompt" (off by default) to attach `und pack` results automatically.

## Explained by your agent

`und explain` uses the coding agent you already have installed to group your codebase into features and write walkthroughs, so und doesn't need an API key. und runs Claude Code and Codex in read-only mode inside an empty folder, and it verifies that no project files changed. It also drops any function or request in the output that doesn't exist in your code, so the file links on the map stay exact from the parser.

```sh
und explain my-project                                               # check stored info, agent, and estimated cost
und explain my-project --run                                         # ask and run the agent
und explain my-project --update                                      # refresh only features whose files changed
und explain my-project --run --command "/path/to/my-agent --print"   # use another agent
und explain my-project --rename looking-at-past-scans "browse scans" # rename a feature (also --hide, --show, --move)
und explain my-project --look islands --words programmer             # pick layout (strips, islands, building) or wording (plain, programmer)
```

If you don't have a CLI agent installed, run `und explain my-project --task` and paste the output into any AI chat. Then pass the JSON answer back with `und explain my-project --answer --file answer.json`. Your renames, hidden features, and moved functions stay intact when the agent runs again.

<details>
<summary>Exact commands und runs for known agents</summary>

| Agent | The command und runs |
|---|---|
| Claude Code | `claude -p --output-format json --permission-mode dontAsk --tools "" --strict-mcp-config --disable-slash-commands --setting-sources user --no-session-persistence --max-turns 4` |
| Codex | `codex exec --sandbox read-only --ignore-user-config --ephemeral --skip-git-repo-check --output-last-message {answer_file} -` |

</details>

## See what your agent did

und can record what your coding agent reads, searches, and edits so you can see what happened while you were away. The Claude Code plugin tracks reads, searches, and edits automatically, and `und mcp` logs map queries. The desktop app also watches plain file saves from any editor or agent.

Open a project in the desktop app to see live badges on files as the agent works. When an agent edits files while you're away, the app offers a quick catch-up walkthrough with a few questions about the code. It marks files you know and flags them again if they change later. You can also inspect sessions in the terminal with `und trail show last --path my-project`.

> [!NOTE]
> Recorded: timestamp, event type, file path, and search text.<br />
> Never recorded: file contents or your prompt text.

The trail stays local in `.und/trail.db`, and git ignores `.und`. Run `und trail clear --path my-project` or delete the file to remove it.

## Screenshots of your app

You can attach a PNG, JPEG, or WebP screenshot (up to 20 MB) to the function that draws it, and und flags the screenshot as out of date when the file changes.

```sh
und screenshot add login.png --at loginRedirect
und screenshot list
und screenshot remove 2
```

An agent using `und mcp` can attach screenshots with `add_screenshot`. und stores a stripped PNG copy locally in your und settings folder, never inside your project repo.

## How the code is laid out

| Folder | What is in it |
|---|---|
| `crates/core` | Scanning, linking, database, map layout, tours, and questions |
| `crates/cli` | The `und` command-line program |
| `crates/app-gpui` | The desktop app |
| `plugin` | The Claude Code plugin |
| `fixtures` | Small sample projects for tests |

Run the test suite with `cargo test`.

## Get help or take part

- Bug reports and feature requests: [open an issue](https://github.com/bayshores/und/issues).
- Questions and ideas: [Discussions](https://github.com/bayshores/und/discussions).
- Contributing: read [CONTRIBUTING.md](CONTRIBUTING.md) and check [good first issue](https://github.com/bayshores/und/labels/good%20first%20issue).
- Security issues: see [SECURITY.md](SECURITY.md) instead of opening a public issue.

## Credits and license

Copyright (C) 2026 bayshores.

und is free software under the GNU Affero General Public License, version 3. You can use, change, and share it. If you share a changed version or run it for others over a network, you must provide its source code under the same license. It comes with no warranty, and the full text is in [LICENSE](LICENSE).

Some logic is ported from Understand-Anything (MIT license). The desktop app uses B612 for UI text and JetBrains Mono for code (SIL Open Font License), and file language icons come from [Simple Icons](https://simpleicons.org) (CC0 1.0). See [NOTICE](NOTICE) for details.
