# Rules for work in this repo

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
2. Every job that compiles Rust uses `Swatinem/rust-cache`. Do not remove
   it, and give a new job that compiles Rust the same step.
3. Before adding a step to a workflow, measure how long it takes. After
   changing a workflow, read the real timings of the next run and compare
   them with the budget:
   ```sh
   gh run view <run id> --json jobs -q '.jobs[] | "\(.name) \(.startedAt) \(.completedAt)"'
   ```
4. Do not do the same work twice in one run, and do not run a job that
   cannot fail. A change to text files only does not start CI.
5. A newer push stops the older run of the same workflow (`concurrency`
   with `cancel-in-progress`). Keep that in every workflow.
6. A check that needs more than its budget does not go into CI. It goes
   into the release workflow or into a workflow that is started by hand.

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
