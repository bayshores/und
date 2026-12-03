<div align="center">

<img src="docs/social-preview.png" alt="und: an exact map of your codebase, read from the code" width="100%" />

<p><b>An exact map of your codebase, read from the code, so you can explain your own project.</b></p>

<p>
  <a href="https://github.com/bayshores/und/actions/workflows/ci.yml"><img src="https://github.com/bayshores/und/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-1f2328?labelColor=0a0b0e" alt="License: AGPL-3.0" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/built%20with-Rust-1f2328?labelColor=0a0b0e&logo=rust" alt="Built with Rust" /></a>
</p>

<p><b>Early alpha (v0.2).</b> und works, and some things will still change. If something breaks, please <a href="https://github.com/bayshores/und/issues/new">open an issue</a>.</p>

<p>
  <a href="#download-it"><b>Download</b></a>
  &nbsp;·&nbsp;
  <a href="#build-it"><b>Build it</b></a>
  &nbsp;·&nbsp;
  <a href="#use-it"><b>Commands</b></a>
  &nbsp;·&nbsp;
  <a href="#desktop-app"><b>Desktop app</b></a>
  &nbsp;·&nbsp;
  <a href="#use-it-from-a-coding-agent"><b>For coding agents</b></a>
  &nbsp;·&nbsp;
  <a href="CONTRIBUTING.md"><b>Contribute</b></a>
</p>

<br />

<img src="docs/app-picture.png" alt="The Map tab of the und desktop app showing und's own code: a row of blue blocks with a white sign for each command, such as und scan and und explain, joined by light beams to brown blocks for the library files they use" width="100%" />

<sub>und's own code in the desktop app. und is a command-line tool, so each white sign is a command you can type, and each beam leads to the library code that the command uses.</sub>

</div>

<br />

## Why und

You build with AI coding agents. The project works. Then someone asks how it works, and you cannot say.

und reads your code with a parser ([tree-sitter](https://tree-sitter.github.io/)) and finds every file, function, link between files, request and command. This part of the map is never written by an AI, so nothing in it is made up.

If you ask, your own coding agent adds more on top: the features of the project (the things a person can do with it), their names, and a short walk through the code of each one. You can use any coding agent, and und needs no API key for it. und checks that every function and request in the agent's answer points at real code, and drops what does not. Without an agent you still get the exact picture, read from the code.

## What it does

<table>
  <tr>
    <td width="40%" valign="top">
      <h3>The picture</h3>
      <p>The Map tab draws your project by its parts. A project with a web app and its own server is drawn as two grounds, one for each, with a bridge for every request the web app sends to the server, like <code>GET /users</code>. A command-line tool is drawn as a row of white signs, one for each command. Each block is a function or a file. Other projects are drawn as the Stack, a building with one floor for each kind of job.</p>
      <p>Click a block, or press "Show code", and its code opens in a glass tray at the bottom, with the lines numbered and the file's place in the corner.</p>
    </td>
    <td width="60%"><img src="docs/app-code.png" alt="The picture of the open-source project full-stack-fastapi-template: blue blocks for the web app and brown blocks for the server, joined by bridges labeled with requests such as GET /users. The EditUser block is chosen, and its code fills a tray at the bottom of the window" /></td>
  </tr>
  <tr>
    <td width="40%" valign="top">
      <h3>See what happens</h3>
      <p>Press "See what happens", or click a bridge or a sign, and the picture follows that request or command one function at a time: from the click in the web app, across the bridge, to the code on the server that answers it. The sentence at the top says what happens at each step, and the tray shows its code. Back and Next, or the arrow keys, move between the steps.</p>
    </td>
    <td width="60%"><img src="docs/app-walk.png" alt="A walk through a small sample web app from und's tests, at its third step. The sentence at the top says: createScan hands the request to postJson, which sends it. Numbered blocks show the steps so far, the POST /scans bridge is lit, and the tray at the bottom shows the code of postJson with Back and Next buttons" /></td>
  </tr>
  <tr>
    <td width="40%" valign="top">
      <h3>What it does, in your agent's words</h3>
      <p>Choose "Tell me what this project does", or press "What it does" on the picture, and und offers to have your coding agent explain the project. Before it starts, it names the agent and about how many tokens the agent will use. The picture can then show the project by its features, as strips, islands or a building. Press "How it works" to walk through one feature.</p>
      <p>You can make it yours: rename a feature, hide it and show it again, or move a function to another feature. Your changes stay when the agent explains the project again.</p>
    </td>
    <td width="60%"><img src="docs/app-features.png" alt="The picture by feature of a small sample project from und's tests, drawn from a stored answer. Three strips are named uploading a video, looking at past scans, and keeping scans on the server. A red note says that SCANS only lives in memory, so every scan is gone when the server restarts" /></td>
  </tr>
  <tr>
    <td width="40%" valign="top">
      <h3>The first screen of a project</h3>
      <p>When a project opens, the app asks what you came for: "Tell me what this project does", "What changed while I was away?" or "I want to change something". For the last one, you type what you want in your own words, and und shows the code whose names match. "Just show me the map" skips the question.</p>
    </td>
    <td width="60%"><img src="docs/app-start.png" alt="The first screen of a project, titled what did you come for, with three small pictures of the project and a button under each: Tell me what this project does, What changed while I was away, and I want to change something. Under the middle one it says 1 file changed since your last commit" /></td>
  </tr>
</table>

The app has three more tabs:

- **Story** is a guided tour in six short stops. It shows what the project is, its main pieces and where each piece starts, and it ends with a few lines you can say out loud.
- **Quiz** asks questions about your own project, such as "which of these files uses this function?". Every answer is a link the scan found in the code, never a guess.
- **Changes** lists the files changed since a commit, the files that use the changed code, and the tests to run. The same list is on the command line: `und diff my-project --since HEAD~1`.

## Speed and size

und is a rewrite of [Understand-Anything](https://github.com/Egonex-AI/Understand-Anything). That project asks AI agents to read every file. und reads the code itself.

Measured on this repository (383 files, 284 of them code) on an Apple Silicon Mac, with a release build of version 0.2.1:

| | und |
|---|---|
| First scan | **0.3 seconds** |
| Scan again with no changes | **0.01 seconds** |
| Program size | **15 MB**, one file, nothing else to install |
| JavaScript in the browser map | **83 KB** (30 KB compressed) |

**Languages:** TypeScript, JavaScript, Python, Rust and Go. Other files appear on the map without their functions.


## Download it

Version 0.2 is still an early alpha. All files are on the [release page](https://github.com/bayshores/und/releases/tag/v0.2.1), with a list of checksums (`SHA256SUMS`).

**In Claude Code**, two lines install und as a plugin, and nothing else is needed. Type them one after the other:

```
/plugin marketplace add bayshores/und
/plugin install und@und
```

Then ask Claude about your project. [What the plugin adds](#claude-code-plugin).

**Without Claude Code**, there are two programs. The desktop app shows the map in its own window. The command-line program `und` runs in a terminal (a window where you type commands), opens the map in your browser, and is the program a coding agent uses. You can use one without the other.

| Your computer | Desktop app | Command-line program |
|---|---|---|
| Mac | [und_0.2.1_universal.dmg](https://github.com/bayshores/und/releases/download/v0.2.1/und_0.2.1_universal.dmg) | [Apple Silicon](https://github.com/bayshores/und/releases/download/v0.2.1/und-aarch64-apple-darwin) · [Intel](https://github.com/bayshores/und/releases/download/v0.2.1/und-x86_64-apple-darwin) |
| Windows | [und-gpui_0.2.1_x64_en-US.msi](https://github.com/bayshores/und/releases/download/v0.2.1/und-gpui_0.2.1_x64_en-US.msi) | [und-x86_64-pc-windows-msvc.exe](https://github.com/bayshores/und/releases/download/v0.2.1/und-x86_64-pc-windows-msvc.exe) |
| Linux | [.deb](https://github.com/bayshores/und/releases/download/v0.2.1/und-gpui_0.2.1_amd64.deb) · [.AppImage](https://github.com/bayshores/und/releases/download/v0.2.1/und-gpui_0.2.1_x86_64.AppImage) | [x86_64](https://github.com/bayshores/und/releases/download/v0.2.1/und-x86_64-unknown-linux-gnu) · [arm64](https://github.com/bayshores/und/releases/download/v0.2.1/und-aarch64-unknown-linux-gnu) |

**Desktop app**

- **Mac:** open the `.dmg` file and drag und into Applications. The app is signed, and Apple has checked it.
- **Windows:** open the `.msi` file. It is not signed yet, so Windows shows "Windows protected your PC". Choose "More info", then "Run anyway".
- **Linux:** install the `.deb` file with `sudo apt install ./und-gpui_0.2.1_amd64.deb`. Or make the `.AppImage` file runnable with `chmod +x und-gpui_0.2.1_x86_64.AppImage` and start it.

**Updates.** From version 0.2.1 on, the desktop app can update itself. Version 0.2.0 cannot, so download 0.2.1 once by hand.

- Open the settings with Cmd and comma on a Mac, or Ctrl and comma on Windows and Linux. The "updates" row shows the version you have, and "Check now" looks for a newer one right away.
- By itself, the app looks once a day. Under "automatic updates" you choose "Off", "Ask first", or, on a Mac only, "Install by itself". Under "pre-releases" you choose whether test versions are offered too.
- When a newer version is found, a notice says what is new, with "Install and restart" and "Not now". After "Not now", the app does not offer that version again by itself.
- und downloads only from this project's GitHub releases, and checks every file against the release's list of checksums before it installs it. On a Mac it also checks Apple's signature, and if the new app does not start, the old one comes back.
- On Windows and with the `.AppImage`, the app installs the update after you say yes. With the `.deb` file, it shows the `sudo apt install` command to run in a terminal instead.

**Command-line program.** One command downloads `und` for your computer, checks it against the release's checksum, and installs it for your user account. It asks for no password.

On a Mac or on Linux, in a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/bayshores/und/main/scripts/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/bayshores/und/main/scripts/install.ps1 | iex
```

Then try it, with the path of your project in place of `my-project`:

```sh
und serve my-project
```

The command puts `und` in `~/.local/bin` (on Windows: `%LOCALAPPDATA%\Programs\und`). If your terminal does not find `und` afterward, the command's last lines say what to do. You can also download a file from the table by hand: make it runnable with `chmod +x <file>` in the folder where you saved it, and on Windows rename it to `und.exe`.

With [Homebrew](https://brew.sh/), on a Mac or on Linux:

```sh
brew install bayshores/und/und
```

With [cargo-binstall](https://github.com/cargo-bins/cargo-binstall), which downloads the same ready-made program instead of compiling it:

```sh
cargo binstall und-cli
```

To get a new release, run `brew upgrade und`, or run `cargo binstall und-cli` again.

## Build it

To build und from the source code instead, you need [Rust](https://rustup.rs/), [Node.js](https://nodejs.org/) 24 and [pnpm](https://pnpm.io/installation).

1. Download this repository and go into its folder:
   ```sh
   git clone https://github.com/bayshores/und.git
   cd und
   ```
2. Build the browser map page:
   ```sh
   cd ui && pnpm install && pnpm build && cd ..
   ```
3. Build the program:
   ```sh
   cargo build --release
   ```

The program is now at `target/release/und` (`und.exe` on Windows). Try it:

```sh
target/release/und serve my-project
```

## Use it

Run these in a terminal, with the path of your project in place of `my-project`.

| Command | What happens |
|---|---|
| `und scan my-project` | Reads the project and builds the map. When you run it again, it reads only the files that changed |
| `und serve my-project` | Scans the project and opens the map in your browser |
| `und rehearse my-project` | Asks 5 questions in the terminal |
| `und diff my-project --since HEAD~1` | Lists what changed since the commit before the last one |
| `und tour my-project` | Prints the tour |
| `und explain my-project` | Shows what und has stored, which agent would run, and what it would cost. `--run` lets that agent explain the project |
| `und explain my-project --update` | Asks your coding agent again only about the features whose files changed |
| `und export my-project --format html` | Writes `und-map.html`, one page that works without internet |
| `und export my-project --format svg` | Writes `und-map.svg`, a picture for your README |
| `und export my-project --format mermaid` | Prints a diagram that GitHub draws inside a README |
| `und query callers loginRedirect --path my-project` | Lists who calls a function. `def`, `callees`, `imports`, `importers` and `about` ask other questions |
| `und pack "fix the login redirect" --path my-project` | Lists the files and functions that matter for that task, most relevant first, each with the reason |
| `und pin add src/auth/login.ts --path my-project` | Pins a file or folder as a starting point: `und pack` lists it first |
| `und trail show last --path my-project` | Lists what a coding agent read, searched and edited in its newest session |
| `und mcp --path my-project` | Lets a coding agent ask the map questions (an MCP server). The agent starts it; you do not run it yourself |

und saves its data in a folder named `.und` inside your project. You can delete that folder at any time. The next scan makes the map again, but what was added to it is gone: the descriptions, the features, your changes to them, your pins, your marks and the agent's trail.

## Desktop app

The map in its own window, written in Rust with [GPUI](https://www.gpui.rs/), a Rust toolkit for app windows. It has four tabs: Map, Story, Quiz and Changes. [What it does](#what-it-does) shows them.

1. On Linux, install the window libraries first (macOS and Windows need nothing extra):
   ```sh
   sudo apt-get install libfontconfig1-dev libfreetype6-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libvulkan-dev libasound2-dev pkg-config
   ```
2. Build and open the app, with the path of your project at the end:
   ```sh
   cargo run --release -p und-app-gpui -- my-project
   ```

The first build takes several minutes. The program is then at `target/release/und-gpui` (`und-gpui.exe` on Windows).

Without a project path, the app opens on a start screen with your recent projects and an "Open a folder" button. Cmd or Ctrl and K finds a file by its name.

The settings (Cmd or Ctrl and comma) hold the theme (light, dark or your computer's choice, or a theme imported from Ghostty, Zed or iTerm), the motion ("Full" or "Less"), the sounds, the coding agent that explains your code, the editor that opens code, and updates. The app makes short, quiet sounds for a button press, a step, and the start and end of an agent's run. They start at "quiet", and you can make them louder or turn them off.

## Use it from a coding agent

`und mcp` lets a coding agent ask the map questions directly, through MCP (the Model Context Protocol): where something is defined, what calls it, what a file imports, and what a change affects. Every answer is read from the code, with file and line.

At the start of a task an agent knows no names yet. For that there is the `pack` tool (`und pack` on the command line): the agent gives the task in plain words and gets the few files and functions that matter, most relevant first, each with the reason it is listed, its line numbers and its signature (the function's name and inputs). The ranking uses only the map: the words of the task are matched against names, paths and code comments, and the links between files carry the score to the files next to a match. The same task on the same files always gives the same list.

```sh
und pack "fix the login redirect" --path my-project
```

**What it saves, measured.** We ran 12 lookup tasks on two projects (135 and 1,605 code files) with and without und, 72 agent runs in all. Every answer was right in every setup. With und's tools the agent used about the same number of tokens on average (21,996 against 21,464) and slightly fewer tool calls. und cost 2,500 to 3,000 extra tokens on a task that one search answers, and halved the tokens on the task that needed many searches. So und does not make simple lookups cheaper; it helps when a question takes several steps through the code. [The full results and their limits](docs/measure-pack-against-search.md).

**Tell the agent where to start.** You often know better than any ranking where the work begins. Pin that file or folder, and `und pack` lists it first, with the reason "you pinned it", and moves up what it links to.

```sh
und pin add src/auth/login.ts --path my-project   # a file, or a folder
und pin list --path my-project
und pin remove src/auth/login.ts --path my-project
```

In the desktop app, click "Pin for my agent", or press P. The button shows next to a file's code, and next to what "I want to change something" found. A pinned block on the Stack says "start here".

> [!NOTE]
> A pin is a hint, not a lock. It changes what und hands to the agent. The agent can still read any other file with its own tools. Pins are the file `.und/pins.json` inside your project.

| Agent | What to do |
|---|---|
| Claude Code with the plugin | Nothing. The plugin starts `und mcp` by itself. |
| Claude Code without the plugin | Run `claude mcp add --transport stdio und -- und mcp` once inside your project. |
| Cursor, Codex and other agents with an MCP settings file | Add a server named `und` with the command `und` and the arguments `mcp --path /path/to/your/project`. |

`und` must be on your `PATH` (the list of folders your terminal searches for programs) for these commands, or use the full path of the program you built.

An agent only uses a tool it knows exists. To tell your agent, run `und agents-note`: it prints a short note for your project's `AGENTS.md` or `CLAUDE.md`. `und agents-note --write` adds the note to that file, once.

### Claude Code plugin

The `plugin/` folder is a [Claude Code](https://claude.com/claude-code) plugin. It adds skills that let Claude answer questions from the map instead of re-reading your files, and write the optional descriptions. A comment at the top of a file is used as its description for free. Claude writes one only for files that have no such comment, and `und enrich-plan` shows the cost before anything is spent. For this repository that is 1 AI call of about 367 tokens, for 2 files.

**Add the file list to each prompt (off by default).** An agent often does not call a tool it could call. With the plugin's setting "Add und's file list to each prompt" on, every prompt you send gets the `und pack` list for its words, and the agent sees it together with your prompt.

- **What is added:** one line that says where the list comes from, then at most 12 files, each with the reason it is listed and the lines of the functions that match. It is about 1,500 tokens at most and never more than 10,000 characters. Your prompt itself is not changed.
- **When nothing is added:** no word of the prompt matches a name, path or comment on the map, the prompt is a slash command, or und was never used on the project.
- **What it costs:** the tokens of the list on each prompt that gets one, and about 0.2 seconds before the agent starts (measured on a project with 2,000 files).
- **To turn it on or off:** run `/config` in Claude Code and change the row "Add und's file list to each prompt".

To install it, type these two lines in Claude Code, one after the other:

```
/plugin marketplace add bayshores/und
/plugin install und@und
```

The first time a skill needs the `und` program, the plugin downloads it from the release for your computer, checks it against its checksum and keeps it. To use a program you built yourself, set the environment variable `UND_BIN` to its path.

## Explained by your agent

The map shows how the files link, but not what the project is for. Your own coding agent can work that out. `und explain` asks it to find the features of the project, the things a person can do with it, and then to walk through the code of each feature. und checks every function, request and line in the answers against the code, keeps what is right, and drops the rest with the reason. The links between files stay the exact map, read from the code.

```sh
und explain my-project            # what is stored, which agent would run, and the cost
und explain my-project --run      # shows the cost, asks, then runs the agent
und explain my-project --update   # the same, only for features whose files changed
und explain my-project --agents   # the agents und found on this computer
```

**No API key.** und holds no API key and no password. It starts the agent program you already installed, and the agent uses its own sign-in.

**Agents und knows.** und runs each of them in its own read-only mode, as the agent's documentation describes, with this exact command. It starts the agent in an empty folder of its own, never inside your project, and gives it the task on standard input (text sent straight to the program, not through a file).

| Agent | The command und runs |
|---|---|
| Claude Code | `claude -p --output-format json --permission-mode dontAsk --tools "" --strict-mcp-config --disable-slash-commands --setting-sources user --no-session-persistence --max-turns 4` |
| Codex | `codex exec --sandbox read-only --ignore-user-config --ephemeral --skip-git-repo-check --output-last-message {answer_file} -` |

`{answer_file}` is a file in that empty folder, where Codex writes its last message. Any other agent runs with `--command`, described below.

**Any other agent.** `--command` runs another program as the agent:

```sh
und explain my-project --run --command "/full/path/to/my-agent --print"
```

Your line is not run by a shell, so special characters like `|` and `;` do nothing. The line is split into words the way a shell splits it, but no shell runs it, so `|`, `;` and `$(...)` are plain text. The program needs its full path, or a name that is on your `PATH`. A relative path like `./my-agent` is refused. The program starts in an empty folder of its own, gets the task on standard input, and prints its answer. In its arguments, `{task_file}` becomes a file that holds the task, and `{answer_file}` a file where it may write its answer instead of printing it. und cannot make another program read only, so pick its read-only settings yourself. und still starts it in the empty folder, and checks afterwards that no file of the last scan changed.

**und checks that no file changed.** After each answer, und reads every file of the last scan again. If one changed, went away or could not be read, und throws that answer away, stores nothing from it, says so, and ends with an error. This is a second check after the read-only mode. It does not see new files or files that git ignores.

**Stopping.** Ctrl+C stops the agent and every program it started. What und stored before that stays. A task that takes too long is stopped too: after 5 minutes for the list of features, and after 3 minutes for each feature.

**The copy-and-paste way.** Without an agent on this computer, `und explain my-project --task` prints the task. Paste it into any AI, save its answer in a file, and hand it in with `und explain my-project --answer --file answer.json`, or pipe it in. und prints what it stored, what it dropped and why, and the command for the next feature.

**From inside the agent's session.** Ask the agent to explain the project, and it can do that through und in its own session. The tool `explain_task` gives it a task with the project's functions and requests. The agent answers with the features of the project, and hands the answer to `explain_answer`. und checks every function and request in the answer against the code, stores what is right, and tells the agent what it dropped and why. Then the agent asks for one task per feature and walks through that feature's code. These tools write only the features, the walk through each one, and a note of each run in `.und/graph.db`. They never change a file of your project or your own edits. und counts the tokens of each task and answer itself, because the agent does not report them.

**Make it yours.** The agent's names and groups are a first guess. You can change them, and your changes stay when the agent answers again, even when its new answer has the same features.

```sh
und explain my-project --rename looking-at-past-scans "browse scans"   # your own name for a feature
und explain my-project --rename looking-at-past-scans ""               # the agent's name again
und explain my-project --hide uploading-a-video                        # leave a feature out of the picture
und explain my-project --show uploading-a-video                        # bring it back
und explain my-project --move "src/client.ts#getJson" --to uploading-a-video
und explain my-project --look islands                                  # strips, islands or building
und explain my-project --words programmer                              # plain or programmer
```

Each feature has a key. und makes it from the agent's name for the feature, in lowercase with dashes, like `looking-at-past-scans`. `und explain my-project --json` lists the key of every feature. A function is named like `src/client.ts#getJson`, as in the map. Each command prints one sentence of what it changed, and `und explain my-project` lists your changes. If a change cannot be made, for example a name that looks like a file or a key that no feature has, und prints the reason and ends with an error.

- **Names.** A name you gave wins over the agent's name for that feature. An empty name gives the agent's name back.
- **Hidden features.** A hidden feature stays stored. It is not drawn, and `--show` brings it back.
- **Moved functions.** A moved function stands in the feature you chose, and no longer in the others.
- **The look.** `strips`, `islands` or `building` is how the picture arranges the features.
- **The words.** `plain` is for someone new to programming, `programmer` for a programmer who is new to this project. They are what the agent is asked to write in the next time. Features already stored keep the words they were written in.

The agent's tools in und never change your edits. The links between files never change, whatever the agent or you do: they stay the exact map, read from the code.

Without any of this, und shows the exact map, read from the code.

## See what your agent did

A coding agent reads, searches and edits many files while you do something else. und can keep a record of that, the trail, so you can see afterwards where the agent was.

- **Claude Code with the plugin:** nothing to do. The plugin records each file the agent reads, each search and each edit.
- **Any agent that uses `und mcp`:** each question the agent asks the map is recorded.

```sh
und trail show --path my-project        # the sessions, newest first
und trail show last --path my-project   # the newest session, event by event
```

**Live, in the desktop app:** open the project in the app while the agent works. On the Stack (the Changes tab, and the Map tab of a project that is drawn as the Stack), the block of a file gets a mark within a second: "the agent read this", "the agent searched here" or "the agent changed this", each with its own shape. The mark goes away after 10 seconds. Beside the map, a short list says what the agent did last, newest first. When the agent makes a new file, it gets a block.

**It works without setup, too:** the app notices every file that is saved in the project, by you in an editor or by an agent that has no hooks. The block of that file says "someone is changing this now" for 10 seconds, and the Changes tab lists it first, under the same words. The map and the list follow within about a second; there is no need to press Refresh. This works with every editor and every agent, and nothing leaves your computer.

**Catch up when you come back.** When an agent changed files since you last looked, the app offers "while you were away" beside the map. It takes about a minute:

1. At most 6 steps, in the order the agent worked. The map goes to the file of each step, and one line says what happened there: "The agent read `account.ts`, then changed `loginRedirect()` in `login.ts`. 3 other files use it."
2. Then up to 3 questions about the changed files. You answer by clicking a block, and the answer is shown in your real code.

A right answer puts a quiet mark on the block of that file: **"you know this"**. und keeps a fingerprint of the file's text with the mark. When the file changes, the same mark says **"changed since you learned it"**. The marks say what is true now. There are no points, streaks or scores.

"Not now" folds the offer to one row, and a click on it opens it again. What you caught up with and your marks are in `.und/understood.json` inside your project.

> [!NOTE]
> **Recorded:** the time, the kind of event (read, search, edit, question to the map, prompt sent, session started or ended), the path of the file, and the words of a search.<br />
> **Never recorded:** what is inside a file, and the text of your prompts.

The trail is the file `.und/trail.db` inside your project. It never leaves your computer, and git ignores the `.und` folder. Nothing is recorded for a project that has no `.und` folder, so und does not appear in projects you never used it on. To delete the trail, run `und trail clear --path my-project` or delete the file.

## Screenshots of your app

You can put a screenshot of your app next to the function that draws it. When that function's file changes, und marks the screenshot as out of date.

und takes no screenshots itself. You give it an image, or your agent gives it one that it saved, for example with a browser tool. und takes PNG, JPEG and WebP files up to 20 MB.

```sh
und screenshot add login.png --at loginRedirect   # add one, by function name or full id
und screenshot list                               # the screenshots, with their numbers
und screenshot remove 2                           # take one away
```

An agent that uses `und mcp` can do the same with the `add_screenshot` tool.

und keeps a clean copy of each image in your settings folder, in `screens`. On a Mac that is `~/Library/Application Support/und`, on Linux `~/.config/und`, and on Windows `%APPDATA%\und`. The copy is never in your project, and it never leaves your computer. A map that came with a project from someone else brings no screenshots.

und deletes the screenshots of an old map only when it can prove that map is gone. und remembers every project folder where it showed a map's screenshots. Those are the folders where you or an agent ran `und screenshot list` or `und screenshot add`, on the command line or through `und mcp`. The screenshots are deleted only when `und scan --fresh` replaced the map in every one of those folders, at least 30 days ago, and each of those folders still holds the new map.

In every other case the screenshots stay. That includes a folder that was moved or deleted, a drive that is not plugged in, and a project whose `.und` folder was deleted.

The check runs at most once a day, after an `und scan` of any project. Each run deletes at most 500 files and prints one line for each map it cleaned up.

There is one case where screenshots are lost. Say you copy a project together with its `.und` folder and never open the copy in und. The copy then shares the map with the original, but und does not know about it. If you run `und scan --fresh` on the original, the copy's screenshots are deleted 30 days later.

## How the code is laid out

| Folder | What is in it |
|---|---|
| `crates/core` | Scanning, linking, the database, the map layout, tours, questions |
| `crates/cli` | The `und` program |
| `crates/server` | The small web server that shows the map in a browser |
| `crates/app-gpui` | The desktop app |
| `ui` | The browser map page (Preact and TypeScript) |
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

Some logic is ported from Understand-Anything, which is MIT licensed. The desktop app and the web page of the map set their text in B612 and their code in JetBrains Mono, both under the SIL Open Font License. The small icons that show a file's language in the desktop app are from [Simple Icons](https://simpleicons.org), released under CC0 1.0; each logo belongs to its owner. Details are in [NOTICE](NOTICE).
