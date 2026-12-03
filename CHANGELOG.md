# Changelog

All notable changes to und are listed here. The newest is at the top.

## 0.2.0 (2026-12-03)

The Map tab now draws a project as a picture that you can follow step by
step. Your own coding agent can now explain what the project is for. The
buttons are new, too.

**A new picture of a project (Map tab)**

- A project with a web app and its own server is drawn as two grounds, one
  for each, with a bridge for every request the web app sends to the server.
  Each bridge says the method and the path, like `POST /scans`.
- Click a bridge, and the picture shows what happens: it follows that
  request one function at a time, from the click to the server. The code of
  each step sits in a panel at the bottom, with the Back and Next
  buttons. The arrow keys work too.
- Click a block, or press "Show code" on a chosen block, and its code grows
  out of the block into the same panel, with the lines numbered and the
  file's place in the corner. The block is lit and tied to the panel. Long
  code scrolls inside the panel. Press Esc or click empty space, and it flows
  back into the block.
- A command-line tool is drawn as a row of white signs, one for each command
  you can type. Click a sign to follow that command into the library code it
  uses, in plain words.
- A project with no server is drawn as areas, one for each feature, once your
  agent has explained it.
- Point at a block, a bridge or a name and a few words by the pointer say
  what a click does. Point at the sentence of a step, and a hint says who
  wrote it and when.

**What the project does, explained by your agent**

- `und explain` asks the coding agent on your computer (read only, with a
  time limit) for the features of the project: the things a person can do
  with it. It then asks for a step-by-step walk through the code of each
  feature. und checks every
  function, request and line in the answers against the code, and keeps only
  what is right. The links between files stay the exact map.
- The picture can show the project by what it does. Each feature is a strip
  with its name, its blocks and its requests. Click a feature's name, and the
  picture walks through it.
- Three looks draw the same project: strips, islands or a building
  (`und explain --look islands`). Your choice is kept.
- You can rename a feature, hide it, or move a function to another feature,
  on the picture (a feature's name and its buttons, or carrying a block) or
  with `und explain --rename`, `--hide`, `--show` and `--move`. Your changes
  stay when the agent explains the project again. The agent is asked again
  only about a feature whose files changed (`und explain --update`), and the
  picture marks which features are out of date.
- In the app, pick "tell me what this project does" on a project that has not
  been explained yet, and the app offers to have your coding agent explain
  it. The offer names the agent and about how many tokens it will use
  (tokens are the pieces of text an AI counts in, about 4 letters each). You
  can start, skip, or choose another agent.
- While the agent works, the picture fills in feature by feature and the
  feature being read is lit. A Stop button stops the agent and keeps what was
  already stored.
- If the run fails, the line at the top of the window says why in one
  sentence, and you can try again.
- The themes panel has an "agent" row. Choose which coding agent explains
  your code, and when und may spend tokens: ask once for each project, ask
  every time, or go ahead. Your yes is kept in your own settings, not in the
  project's `.und` folder, which can come with a project you cloned.
- A coding agent that works through the MCP server can fetch the task and
  hand in its answer itself (`explain_task`, `explain_answer`).

**Getting started**

- When a project opens, the app asks what you came for, with three choices:
  understand the project, see what changed while you were away, or find where
  to change something. For the last one, you type what you want in your own
  words.
- The app uses the B612 and JetBrains Mono fonts and plain lowercase
  sentences.

**Buttons and feel**

- Every action is a button. A button is round with a small drawing in it, or
  a capsule with a few words. The key that does the same shows above it when
  you point at it.
- The buttons look like glass. They show the picture under them a little
  larger, light up toward your pointer, and float a few pixels against the
  picture as the pointer moves. When you press one it squashes a little and
  springs back. With "motion" set to "less" in the themes panel (or when your
  computer asks for less motion), nothing moves.
- Point at a feature's name and its Rename and Hide buttons appear together.
- The app has short, deep, dry sounds for pressing a button, taking a step,
  blocks landing, and the start, answer, end and failure of an agent's run.
  They start at "quiet". Change this in the themes panel under "sounds": off,
  quiet, medium or loud.
- On a Mac, zoom the map with a two-finger pinch.

**Commands and agents**

- `und explain` has the new options above. `und pack` and `und pin` are as
  before.
- You can add a screenshot of your app to a function with
  `und screenshot add`, and an agent can do the same with the
  `add_screenshot` tool.
- und finds the commands of a command-line tool written in Rust, Python,
  TypeScript or Go, including Go commands made with cobra that are spread
  over a package. It finds data that is set at the top level of a file, and
  who reads and writes it. It follows the path aliases in a `tsconfig.json`
  the way TypeScript does.

**Safer to use on a project you did not write**

- A `.und` folder can come with a project, made by someone else. und does
  not trust such a folder. It leaves out the features, descriptions,
  screenshots and agent trail (the record of what an agent read and edited)
  in it, in the app and on the command line. The exact map still shows,
  because a scan reads the code again.
- On the command line, `und scan` says in one sentence that the map is
  someone else's. The commands that show the agent's words stop with the
  same sentence, and so do the MCP server's explain tools. `und scan --fresh`
  replaces the map with one of your own.
- In the app, nothing is said until you ask it to explain the project. Then
  that run stops, and the line at the top of the window gives the same
  sentence, which names `und scan --fresh`. The app has no button for
  starting fresh yet.
- und never writes through a link (a shortcut to another file): not the files
  in `.und`, not the agent note and not an export.
- A screenshot you add is read safely, and the agent trail does not record a
  path whose text names a network place.
- A running agent, and everything it started, is stopped when und stops:
  when you press Ctrl-C on the command line, when the app quits, and when a
  window closes (that window's agent). Even if und is killed or crashes, the
  agent is ended too.
- When two und programs use one map, the second waits for the first (up to 10
  seconds) and then says the map is busy.

**Install**

- One command installs `und` on a Mac or Linux, and one on Windows (see the
  README).
- You can also install with Homebrew (`brew install bayshores/und/und`) or
  with cargo-binstall (`cargo binstall und-cli`). Each release updates both.
  The Claude Code plugin downloads the program from the same release.

**Fixed**

- A line of the Story that showed a timing, and two flaws of the flat map.
- The picture keeps your zoom when a name would leave the window, and a click
  on a block of the picture by feature picks the block that is drawn.
- The command line says in plain words when a map was made by someone else.

## 0.1.0 (2026-12-01)

The first version other people could try, an early alpha. What it did:

- **Map:** an exact map of a project, read from the code with the
  tree-sitter parser: its parts, folders, files and functions, with an arrow
  wherever one uses another. Search finds any file, function or class.
- **Tour:** the project told as a story, one step at a time, ending with one
  paragraph you can say out loud.
- **Rehearse:** questions about your own project. Every answer is a link the
  scan found in the code.
- **Changes:** what changed since a commit, what else uses the changed code,
  and which tests to run.
- **Languages:** TypeScript, JavaScript, Python, Rust and Go.
- **Ways to use it:** the `und` command-line program, the map in a browser
  (`und serve`), a map exported as one web page or picture (`und export`),
  a desktop app, and a Claude Code plugin.
