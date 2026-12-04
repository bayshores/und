# Rules for work in this repo

Several people work on und, and each of them may use a coding agent
(Claude Code, Codex, Cursor, Copilot or another one). These rules are for
all of them, people and agents alike. `CLAUDE.md` loads this file, so
Claude Code reads it too.

## The landing page lives in its own repo

The website for und (the landing page, issue #66) is in a separate,
private repo: `bayshores/und-site`. The local copy sits next to this
one, in a folder named `und-site`.

- Website work happens there, app work happens here. Do not add a
  landing page or website files to this repo.
- Track website work in this repo's issues (#66), where everyone looks.
- If you change something the page describes (what und does, install
  commands, download file names, versions, screenshots), say that the
  page may need the same change.

## Plan and track all work in GitHub issues

The GitHub issues of this repo are the one shared list of what is
planned, who is doing it, and what is done. Work without an issue is
invisible to everyone else, and two people (or two agents) end up
building the same thing.

**Before you start**

1. Look for an issue that already covers the work, and for open pull
   requests that touch the same files:
   ```sh
   gh issue list --search "<a few words>"
   gh pr list
   ```
2. No issue yet: open one (`gh issue create`). See "Writing an issue"
   below.
3. The issue is assigned to someone else: do not work on it. Comment on
   it instead.
4. Take the issue, so others see that it is yours:
   ```sh
   gh issue edit <number> --add-assignee @me
   ```

**Big work**

Work that takes more than about a day gets one parent issue for the goal
and one sub-issue for each step. A plan that an agent writes goes into
these issues, not only into a local file that nobody else can read.

**While you work**

- Start the branch name with the issue number: `42-overview-page`. A
  scratch or design branch gets one too.
- Give each issue its own folder (a git worktree), made from the newest
  `main`. Never switch branches in a folder that another agent may use:
  ```sh
  git fetch origin
  git worktree add ../und-wt/42-overview-page -b 42-overview-page origin/main
  ```
- Push after the first commit and open a draft pull request, with
  `Closes #42` in its description (`gh pr create --draft`). Work that
  exists on one computer only is invisible to the others and can be lost.
- Take in `main` at the start of each work session:
  `git fetch origin && git merge origin/main`. A branch that waits
  collects conflicts.
- Mention the issue in each commit message, on its own line at the end:
  `Part of #42`.
- Comment on the issue when a step is done, when the plan changes, or
  when you are stuck. A few lines: what changed, what is next.
- Found a different problem on the way? Open a new issue for it instead
  of fixing it inside this one.

**When you finish**

- Mark the pull request ready (`gh pr ready`). It goes into `main`, and
  merging it closes the issue. The checks on GitHub start only now, so
  run them on your own computer before (see `CONTRIBUTING.md`).
- One pull request per issue where you can. A pull request for a parent
  issue's step closes that step's sub-issue.
- After the merge, remove the folder and its build folder:
  `git worktree remove <folder>`. GitHub deletes the merged branch on
  its side.
- `main` takes changes only through a pull request whose check
  "CI result" passed. Do not wait for CI yourself: once the pull request
  may be merged, `gh pr merge --auto --merge` lets GitHub merge it when
  the check passes.

**Writing an issue**

- Title: what changes, in plain words, for example "Show an overview page
  before the map".
- Body, in this order: what and why; "Done when" as a checklist; the
  files it will likely touch; what is left out of it.
- Label: `bug` for something that works wrong, `enhancement` for new or
  changed behavior, `documentation` for text only.
- Write for someone who never saw your chat with an agent: no "as we
  discussed", no paths on your own computer like `/Users/you/...`. This
  repo is public, so leave out anything private.

**For agents**

- Use the `gh` command line tool for issues and pull requests.
- At the start of a session, run `gh issue list` and read the issues
  that touch your task before you plan anything.
- Keep the issue up to date as you go. The person you work for, and the
  other people on the project, read the issue, not your chat.
- Before a session ends or its context runs out, write in the issue what
  is done, what is next and the branch name. Another agent must be able
  to continue from the issue alone.
- A helper agent you start knows only what you tell it. Give it the
  issue number and its folder in its first prompt.

## Keep CI and release builds fast

The checks on GitHub (`.github/workflows/`) must not become a wait. A slow
check is a bug, and it is fixed like one.

**Budgets, with a warm build cache**

| Workflow | Budget for its slowest job | Hard limit (`timeout-minutes`) |
|---|---|---|
| CI (`ci.yml`), every push | 3 minutes | 10 minutes |
| Release (`release.yml`), every tag | 6 minutes | 20 minutes |

**Rules**

1. Never raise a `timeout-minutes` value to make a slow job pass. Find out
   why the job is slow and fix that.
2. Every job that compiles Rust uses `Swatinem/rust-cache` with
   `save-if: ${{ github.ref == 'refs/heads/main' }}`. Do not remove it,
   and give a new job that compiles Rust the same step. Pull requests
   read the shared cache from `main` without writing throwaway caches
   that fill GitHub's 10 GB limit and evict release caches.
3. Before adding a step to a workflow, measure how long it takes. After
   changing a workflow, read the real timings of the next run and compare
   them with the budget:
   ```sh
   gh run view <run id> --json jobs -q '.jobs[] | "\(.name) \(.startedAt) \(.completedAt)"'
   ```
4. Do not do the same work twice in one run, and do not run a job that
   cannot fail. A pull request with text files only runs two small jobs
   and compiles nothing: "Find what changed" and "CI result", a few
   seconds each. A pull request that only changes `crates/app-gpui/`
   runs formatting and the desktop app job, not the 3-OS `core`/`cli`
   matrix; a pull request that only changes `crates/cli/`, `plugin/`,
   or `scripts/` skips the desktop app job. A draft pull request runs
   one small job; the full checks wait until it is marked ready.
5. A newer push stops the older run of the same workflow (`concurrency`
   with `cancel-in-progress`). Keep that in every workflow.
6. A check that needs more than its budget does not go into CI. It goes
   into the release workflow or into a workflow that is started by hand.

**Watch for slowdowns proactively**

Do not wait to be asked before flagging or fixing build, CI, or
workspace slowdowns. Whenever you notice any of the issues below,
either fix it in a small issue or open an issue and explain it in plain
words:

- **GitHub cache creeping past 8 GB**: CI prints a warning on `main`
  when `gh api repos/bayshores/und/actions/cache/usage` crosses 8 GB.
  Delete stale caches (`gh cache list` / `gh cache delete`) and find
  which job saved a non-`main` or duplicate cache.
- **Jobs running over budget or queueing on macOS**: Check real job
  timings (`gh run view`) and look for unchanged crates being tested,
  cache misses, or duplicate runs competing for macOS runners.
- **Duplicate release runs on a version bump**: When committing a pure
  version bump right before pushing a `v*` tag (no third-party library
  changes), add `[skip ci]` to the commit message so pushing to `main`
  does not launch a cache-warm release build that fights the tag build
  for macOS runners.
- **Too many tiny colliding pull requests**: When fixing several small
  issues in the same area (especially `crates/app-gpui/`), batch
  related fixes into one issue and one pull request instead of opening
  many 1-file pull requests that conflict and queue runners. Still keep
  separate issues for unrelated features or work owned by different
  contributors.
- **Local workspace and Rust toolchain drift**: Remove your worktree
  with `git worktree remove` as soon as your pull request merges. If
  local `rustc --version` falls behind CI's Rust version, or if new
  worktrees recompile all dependencies from scratch (for example when
  `sccache` is not enabled), flag or fix it right away.

**How the release cache works**

A cache saved by a tag can only be read by that same tag, so tags never
save one. A push to `main` that changes `Cargo.lock` or `release.yml` runs
the release builds without signing or publishing, and saves the cache. The
next tag reads it and only compiles this project's own code.

`Swatinem/rust-cache` names a cache after the job, not after the workflow.
Two jobs with the same name in two workflows therefore share one cache,
and the second one never saves its own build. Give such a job its own
`key`. After a run, the step "Post Run Swatinem/rust-cache" must not say
`Cache up-to-date` for a job whose build log still shows `Compiling` for
libraries from crates.io.

**Tools on the macOS runner**

GitHub's macOS runner has an Apple Silicon (arm64) processor. A tool that
is installed as an Intel (x86_64) program still works, but macOS runs it
through Rosetta, and also every program it starts, the linker included.
That made the Mac app build 1 to 4 minutes slower. The step that installs
a tool prints `file <tool>`: on macOS the line must say `arm64`. Tool
versions are fixed in the workflow, so a new release of a tool cannot
change a build by itself.
