# Changelog

All notable changes to und are listed here. The newest is at the top.

## 0.3.1 (2026-12-18)

This patch release fixes 3D notebook visual stacking, Story canvas framing, panning bounds, and label overlaps on multi-notebook projects.

- Grouped dense multi-notebook visuals cleanly by `.ipynb` file (charts before tables) so multi-notebook repositories show one hero chart card and compact pins instead of an overlapping pile of pills.
- Fixed Story, Quiz, and Changes canvas framing so visuals and ground labels use the full canvas instead of getting squeezed into the top strip, and kept visuals visible on Map alongside the Explain offer bar.
- Prevented pins, orbiting cards, and exact-map notes from covering ground, file, block, or bridge labels, and tethered pin stems directly to their blocks.
- Clamped 3D panning proportionally to viewport size and zoom so scrolling cannot push the scene off-screen while leaving detached pills or ground labels behind.
- Made 3D visual cards and pins clickable inside Story, Quiz, and Changes, and enriched Story Step 1 with the lead notebook topic when a project uses a generic template README.

## 0.3.0 (2026-12-17)

This release is a major upgrade to und's 3D map, language coverage, AI explanations, offline sharing, and built-in Update Manager.

**3D map, desktop experience, and notebooks**

- Redesigned the 3D map for large multi-part repositories into a balanced 2D-clustered archipelago with readable roof labels, glowing cross-part bridges, clickable walkthroughs, and up to 8x faster rendering on large monorepos.
- Stopped the CLI view from hiding desktop and web apps in hybrid repositories, filtered internal hidden hook commands out of CLI views, and kept ground labels clear of bridges and buttons.
- Added floating code-verified Ask bar, full-canvas Story walkthrough, Jupyter Notebook (`.ipynb`) & dataset support with embedded plots and DataFrame tables, and a Liquid Glass Visual Lightbox.
- Removed the duplicate Ask button on Story, lifted the 3D scene above the bottom Story bar so ground labels stay uncovered, removed orphaned Walkthrough headings, eliminated phantom Quiz pins on empty floor, and fixed single-line Lightbox code wrapping.

**Update Manager, auto-updates, and in-app changelogs**

- Added a dedicated Updates section in Settings with current version status, last-checked time, direct Install and restart and Check now buttons, automatic update controls (Off / Ask first / Auto), and collapsible What's new release notes that work offline and merge live GitHub releases.
- Upgraded automatic updates so updates deferred while a scan or coding agent is running install automatically as soon as work finishes.
- Upgraded the floating update notice to Liquid Glass with a one-click What's new button and added a subtle update-ready indicator dot on the Settings button.

**18 languages, sharper search, unified AI, and offline HTML export**

- Expanded real language parsing from 6 to 18 languages: added tree-sitter extractors and import/call resolvers for Java, C, C++, C#, Ruby, PHP, Swift, and Kotlin, embedded script and frontmatter extraction for Vue, Svelte, and Astro, and SQL schema extraction.
- Added zero-AI project and part summaries from README files, manifests, and module doc comments, disambiguated duplicate filenames in Tour, unified and batched `und explain` (cutting repeated prompt overhead by ~50%), and upgraded Quiz to focus on architecture instead of boilerplate or name-matching trivia.
- Upgraded `und ask` conceptual search with term-rarity and path boosting, aggregated child method links in `und query about <Class>`, wrapped overflowing SVG export titles, and added self-contained offline interactive HTML maps (`und export --format html` / `--html`).

## 0.2.4 (2026-12-04)

This patch release fixes in-app updates on macOS.

- Fixed the macOS desktop updater failing when opening release `.dmg` files
  that carry the embedded license prompt (`Agree Y/N?`). The updater now
  accepts the prompt automatically while mounting the disk image, with a macOS
  regression test covering both plain and license-prompting disk images.

## 0.2.3 (2026-12-04)

This version brings a unified Liquid Glass desktop interface, bespoke 3D polish
across every workspace tab, a live coding-agent status pill in the top bar, an
in-app CLI installer inside Settings, and major performance improvements that
eliminate idle redraws and speed up pan and zoom.

**Liquid Glass desktop UI and bespoke 3D views**

- Unified Liquid Glass styling across Settings, sidebars, Search, and the top
  toolbar, validated by a 52-screenshot headless visual QA pass that fixed
  spacing, alignment, clipping, and overlap across views.
- Extended bespoke 3D map visuals across all workspace tabs, with smoother mouse
  3D Move mode, `20°–76°` camera tilt limits, anti-overlap labels and notes, and
  a calmer hover credit.
- Replaced the old Themes modal with a 3-section Settings overlay covering
  Appearance, Command Line Tool, and Updates.
- Added a metallic-shine Agent Logo status indicator in the top bar for Claude
  Code, Codex, and Antigravity with live MCP session tracking and hover-reveal
  status.

**Saved progress, Story, Quiz, and cleaner scans**

- Saved explain progress now shows up right on the Ways In, Welcome, and map
  screens so you can see where your explanations stand at a glance.
- Fixed Story Step 6 layout and file-pill jump focus so clicking a file pill
  brings the right code into view cleanly.
- Improved Quiz with distinct answer roles, full-width code proof, inline retry,
  and map sync.
- Scans and the Changes tab now ignore `CACHEDIR.TAG` and `target-*` build
  folders automatically.

**Performance and responsiveness**

- Eliminated idle 60–120 Hz redraw loops so the desktop app uses zero idle
  redraws when nothing is changing.
- Cached per-frame I/O and sheet proofs, offloaded background saves, virtualized
  Outline and Changes lists, and optimized canvas pan and zoom hot paths.
- Added headless performance gates to keep frame times and idle behavior fast.

**CLI manager and faster releases**

- Added a built-in CLI installer and manager inside Settings and bundled the
  `und` CLI binary inside desktop installers.
- Sped up macOS release builds by compiling Apple Silicon and Intel targets in
  parallel.

## 0.2.2 (2026-12-04)

This version finishes the guided desktop app experience, adds file and change
walks, brings screenshots onto the map, improves concurrent safety and polish
from a full QA pass, and gives release downloads plain filenames.

**Guided map and explanations**

- Projects without a server (command-line tools, libraries, and single-folder
  projects) can now be explained by your coding agent.
- When an agent explain run stops early, the app shows a clear notice with a
  Continue button that finishes the remaining features.
- Make it yours: pick strips, islands, or a building look, switch between plain
  and programmer wording, and rename, hide, show, or move features on the map.
- When code changes after an explain run, out-of-date features are flagged so
  you can refresh only the ones that changed.
- From the project start screen, choose "Change something" and type in your own
  words to light up matching features and functions on the exact map.
- Feature walks frame islands and buildings cleanly and show end-of-walk
  explanations.

**Walk a file and walk a change**

- Walk a file's stored lesson step by step in the desktop app, or click
  "Explain this file" to have your coding agent write one.
- Walk a change piece by piece with und's own sentences, or ask your coding
  agent to explain the change and fill in the change walk.

**Screenshots on the map**

- Attached screenshots now stand directly in the map next to the code that
  draws them.
- Choose, paste, or drop a screenshot in the desktop app and point it at code,
  or pick from screenshot candidates found in your project and READMEs.

**Read-only projects and safe concurrent use**

- When a project folder is read-only, und stores its exact map in a private
  cache folder, shows a one-time notice, and guards pins cleanly.
- Concurrent `und scan` runs on a fresh project wait on an advisory lock
  instead of failing with "database is locked".
- Desktop updates wait politely while another und process is running before
  replacing files.

**Polish, layout, and QA fixes**

- Unified hover, press, and view-change transitions across the desktop app, and
  clearer feedback when a feature has no walk yet.
- Every walk stop carries a numbered flag, bridge request names and file names
  stay clear of blocks and inside the window, and command signs stay apart on
  crowded pictures.
- Fixed keyboard and mouse details across Find, Projects, Settings, the agent
  screen, commit picker, code tray clipping, feature renames, and hover/click
  edits, with state cleanly isolated across projects and modes.
- Clicking a CLI command on the map opens that command's own lines in the code
  tray, and Quiz, Story, and walk tray buttons stay steady without flickering.
- Foreign map banners and "Start fresh here" now work for building-only
  projects, and broken agent trails report clearly and can be cleared with
  `und trail clear`.
- Applied plain, consistent wording across the desktop app, CLI, MCP, and docs.

**CLI, MCP, and downloads**

- Release downloads now use plain OS names (`und-mac.dmg`,
  `und-windows-x64.msi`, `und-linux-x64.AppImage`, `und-linux-x64.deb`, and
  `und-cli-*`) with direct download links at the top of each release page. The
  updater and install scripts support both the new names and older releases.
- Rewrote the README in shorter, plain English.
- Added beginner-friendly CLI aliases, binary file guards, better scan output,
  and clearer errors for invalid flag combinations, large `und pack` token
  limits, and `und pin` paths with `--path` and `--db`.
- Suggested Rust test commands now resolve Cargo package names accurately.
- Improved MCP output size limits, home-folder guard, empty pack handling, and
  clearer replies for ambiguous, wrong-kind, or typo queries.

**Removed**

- The map in the web browser is gone, and so are `und serve` and
  `und export --format html`. The desktop app is now the one way to see the
  map. `und export` still makes a picture (`--format svg`), a Mermaid
  diagram (`--format mermaid`) and an Understand-Anything file
  (`--format ua-json`).
- Building und no longer needs Node.js or pnpm.

## 0.2.1 (2026-12-03)

This version fixes what we found when we tried 0.2.0 on real projects. The
desktop app can now also update itself.

**Updates in Settings (new)**

- The settings panel has an updates row. Once a day, the app looks for a
  newer version of und, or right away when you press "Check now". You can
  turn the daily look off.
- A notice says what is new in the newer version, with "Install and restart"
  and "Not now". After "Not now", the app does not ask again about that
  version. You can also let the app install updates by itself.
- und downloads only from GitHub, and checks every file against the release's
  checksum before it installs it. On a Mac, the old app comes back if the new
  one does not start. A `.deb` install shows the `apt` command to run instead.
- The settings panel and the agent screen work with the keyboard. Cmd or
  Ctrl and comma opens the settings, and Cmd or Ctrl, Shift and A opens the
  agent screen.

**Opening projects and their maps**

- When you open a project while another one is open, a strip above the open
  project shows the progress. If the new project cannot be read, the strip
  says why and the open project stays. A "Stop" button ends the reading.
- While a project is read on the welcome screen, the app shows what it is
  reading, and a "Stop" button ends the reading.
- When the folder of the open project is moved or deleted, the app says so
  and offers a button back to your projects.
- When a project's map is broken, the app offers to make a new one with a
  button, and the command line names `und scan --fresh`. Before, both showed
  the database's own error.
- When a map cannot be written because a file or folder is read-only, und
  says which one, and how to keep the map somewhere else with `--db`.
- A project that came with a map someone else made now shows its picture.
  The app says why the other person's words are missing, and a "Start fresh
  here" button replaces the map with one of your own.
- A map belongs to its project folder. A `.und` folder copied from one of
  your projects into another no longer shows the first project's features
  and notes over the second project's code.

**The picture**

- A feature you hide can be shown again with "Show it again". The last
  feature on the picture cannot be hidden.
- When the map refuses to hide or move a feature, the app says why next to
  the feature's name, and the feature stays in sight.
- Everything you can click shows the pointing hand and lights up when you
  point at it. Things that do nothing on a click no longer light up.
- Keys show only when you point at a button. The welcome screen's buttons
  are glass buttons too.
- A block's code in the tray can be scrolled and closed with the keyboard.
- Saving a file no longer ends a walk when the walk's steps stay the same.
- After "Not now", the picture keeps a "What it does" button that brings
  back the offer to have your agent explain the project.
- The picture stays readable while the agent looks for the first feature.
- "See what happens" shows only when there is a command to follow.
- Names, tags and file names no longer cover each other on crowded
  pictures.

**Wording**

- Buttons in the app use sentence case, and the app's hints and messages
  are plain sentences.
- The command line, the MCP tools and their help use plain words. `und query`
  suggests names when it finds nothing, and a long argument is not repeated
  back in full.
- The Changes panel names the agent you use, not always Claude Code.

**Scanning**

- A FastAPI app with a web app is drawn as a web app and a server, with the
  requests between them. Requests sent through generated API clients are
  found too.
- A project like Outline, with the web app and the server in one
  `package.json`, gets its own server part. Routes in test files are left
  out.
- A Go project with several command-line tools (cobra commands spread over
  packages) shows the right commands, named from the main command.
- A scan with no changed files is much faster. It reads no file again and
  does not write the map again.
- `und scan` says which files it skipped because they are larger than 1 MB,
  and says so when it finds no code it reads in the folder.
- Tours pick better start files and project summaries on real projects.
- `und scan` on a file, instead of a folder, says so in one sentence.

**Install**

- The Mac app itself now carries Apple's notarization ticket, not only the
  disk image. macOS can check the app without going online.

## 0.2.0 (2026-12-03)

The Map tab now draws a project as a picture that you can follow step by
step. Your own coding agent can now explain what the project is for. The
buttons are new, too.

**A new map of a project (Map tab)**

- A project with a web app and its own server is drawn as two areas, one for
  each, with a bridge for every request the web app sends to the server.
  Each bridge says the method and the path, like `POST /scans`.
- Click a bridge, and the map shows what happens: it follows that
  request one function at a time, from the click to the server. The code of
  each step sits in a panel at the bottom, with the Back and Next
  buttons. The arrow keys work too.
- Click a block, or press "Show code" on a chosen block, and its code opens
  in the same panel at the bottom, with the lines numbered and the file's
  place in the corner. Long code scrolls inside the panel. Press Esc or
  click empty space to close it.
- A command-line tool is drawn as a row of signs, one for each command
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
  sentences outside buttons.

**Buttons and feel**

- Every action is a button. A button is round with a small drawing in it, or
  a capsule with a few words. The key that does the same shows above it when
  you point at it.
- The buttons have a frosted glass look and respond to your pointer. With
  "motion" set to "less" in the settings panel (Cmd or Ctrl and comma, or
  when your computer asks for less motion), nothing moves.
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
- und checks a screenshot's file format, size and pixel limits before
  decoding it, saves a re-encoded PNG copy without hidden metadata, and the
  agent trail skips paths that look like network locations.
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

- Removed a stray timing line from the Story tab and fixed two layout flaws
  in the flat map.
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
