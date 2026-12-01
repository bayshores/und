# Does und help a coding agent? A measurement

Tools that give an agent a map of the code often advertise large savings
("60 times fewer tokens"). Those numbers compare against an agent that
reads every file, and no agent does that. This page compares und with
what an agent really does without it: search and read.

**Measured on November 30, 2026, with und at commit `3ab4e32` and the
model `claude-sonnet-5-5` in Claude Code 2.1.333.**

## The result in short

- **Right answers: the same.** Every setup answered all 12 tasks right,
  in both runs of each (24 of 24).
- **Tokens: about the same on average, more on simple lookups.** A run
  with und's tools used 21,996 tokens on average, a run with plain search
  21,464. On 9 of the 12 tasks plain search used the fewest tokens.
- **Where und cost tokens:** a task that one search answers ("which file
  holds this text?"). The agent ran the same single search, and und's
  tools added 2,500 to 3,000 tokens, because the description of each tool is
  sent with every request.
- **Where und saved tokens:** the one task that needed many searches
  ("which method computes the value the app compares, and what calls
  it?"). Plain search: 7.5 tool calls and 69,639 tokens. With und: 2.5
  tool calls and 33,730 tokens, about half.
- **Tool calls: slightly fewer with und** (1.96 per task against 2.17).
- **The list in the prompt did not pay off here.** Adding the `und pack`
  list to each prompt (the plugin's setting, off by default) cost about
  5,000 more tokens per run and changed no answer.
- **The agent used und's tools in 12 of 24 runs** when it had them. For
  the other 12 it chose a plain search, and for those tasks that was the
  cheaper choice.

So und does not make an agent cheaper on simple lookups, and this test
does not support a claim that it does. It helped where a question needs
several steps through the code.

## What was run

Three setups, each with the same model and the same question:

| Setup | What the agent has |
|---|---|
| `search` | Only the tools Read, Grep and Glob |
| `und` | The same, plus und's tools (`und mcp`) and the note that `und agents-note` writes for a project's `AGENTS.md` |
| `und+list` | The same as `und`, plus the `und pack` list added to the prompt |

Two projects:

| Project | Code files | What it is |
|---|---|---|
| und | 135 | This repository at commit `3ab4e32`, a Rust workspace |
| nest | 1,605 | [NestJS](https://github.com/nestjs/nest) 11.1.0, a TypeScript framework |

12 tasks, 6 on each project, of five kinds: what calls a function, what
a change affects, where a string is, a change across several files, and
finding code from a description. Each task ran twice in each setup:
72 agent runs. They cost $1.29 in all at the model's list price.

A run is right when the last line of the answer names every file, class
or constant the task asks for, and none that the task rules out. A
script checks this, not a model. The tasks and their answers are in
[`bench/tasks.json`](../bench/tasks.json).

## The numbers

"Tokens" is everything the model read and wrote in a run, counted over
all its steps. Most of it is the same text read again at each step,
which costs a tenth of the price; that is why the price differs less
than the token count.

Each number is the middle value (median) of the runs, except the right answers (a count) and the price (a mean).

### All tasks

| Setup | Right answers | Tool calls | Of them und's | Tokens | Tokens written | Price per run | Time |
|---|---|---|---|---|---|---|---|
| search | 24 of 24 | 1 | 0 | 13,350 | 470 | $0.017 | 5 s |
| und | 24 of 24 | 2 | 0.5 | 23,169 | 470 | $0.016 | 4 s |
| und+list | 24 of 24 | 1 | 0 | 20,746 | 475 | $0.021 | 5 s |

### nest (1,605 code files)

| Setup | Right answers | Tool calls | Of them und's | Tokens | Tokens written | Price per run | Time |
|---|---|---|---|---|---|---|---|
| search | 12 of 12 | 1 | 0 | 12,632 | 374 | $0.010 | 4 s |
| und | 12 of 12 | 2 | 0 | 15,946 | 446 | $0.011 | 4 s |
| und+list | 12 of 12 | 1 | 0 | 19,972 | 398 | $0.016 | 4 s |

### und (135 code files)

| Setup | Right answers | Tool calls | Of them und's | Tokens | Tokens written | Price per run | Time |
|---|---|---|---|---|---|---|---|
| search | 12 of 12 | 2.5 | 0 | 23,538 | 872 | $0.024 | 8 s |
| und | 12 of 12 | 2 | 1 | 26,272 | 560 | $0.020 | 5 s |
| und+list | 12 of 12 | 2 | 0 | 31,772 | 656 | $0.026 | 5 s |

### Each task

| Task | Kind | search | und | und+list |
|---|---|---|---|---|
| und-callers | what calls a function | 2/2 right, 2.5 calls, 19,837 tokens | 2/2 right, 1.5 calls, 19,546 tokens | 2/2 right, 1 calls, 20,746 tokens |
| und-impact | what a change affects | 2/2 right, 2 calls, 18,650 tokens | 2/2 right, 3 calls, 24,409 tokens | 2/2 right, 2.5 calls, 28,756 tokens |
| und-string | where a string is | 2/2 right, 1 calls, 11,970 tokens | 2/2 right, 1 calls, 15,005 tokens | 2/2 right, 1 calls, 19,986 tokens |
| und-several-files | a change across several files | 2/2 right, 2 calls, 24,084 tokens | 2/2 right, 3 calls, 32,786 tokens | 2/2 right, 3 calls, 42,503 tokens |
| und-find | find code from a description | 2/2 right, 4 calls, 32,602 tokens | 2/2 right, 2 calls, 28,532 tokens | 2/2 right, 2.5 calls, 31,772 tokens |
| und-who-computes | what calls a function | 2/2 right, 7.5 calls, 69,639 tokens | 2/2 right, 2.5 calls, 33,730 tokens | 2/2 right, 3.5 calls, 49,053 tokens |
| nest-callers | what calls a function | 2/2 right, 1 calls, 12,973 tokens | 2/2 right, 1 calls, 15,476 tokens | 2/2 right, 1 calls, 20,010 tokens |
| nest-callers-2 | what calls a function | 2/2 right, 1 calls, 12,476 tokens | 2/2 right, 2 calls, 15,764 tokens | 2/2 right, 1 calls, 19,896 tokens |
| nest-impact | what a change affects | 2/2 right, 1.5 calls, 18,096 tokens | 2/2 right, 2.5 calls, 24,109 tokens | 2/2 right, 2.5 calls, 32,288 tokens |
| nest-string | where a string is | 2/2 right, 1 calls, 12,014 tokens | 2/2 right, 2 calls, 23,169 tokens | 2/2 right, 1 calls, 19,778 tokens |
| nest-several-files | a change across several files | 2/2 right, 1.5 calls, 12,845 tokens | 2/2 right, 2 calls, 15,960 tokens | 2/2 right, 1.5 calls, 20,688 tokens |
| nest-find | find code from a description | 2/2 right, 1 calls, 12,382 tokens | 2/2 right, 1 calls, 15,460 tokens | 2/2 right, 1 calls, 19,940 tokens |

## What this test cannot say

- **12 tasks, two runs each, one model.** A difference on one task can
  be chance. The largest effect (the task with many searches) showed in
  both of its runs.
- **The tasks name what they look for.** 9 of the 12 tasks give the
  exact name or text. A search finds an exact name at once, so these
  tasks favor plain search. Only 3 tasks describe code without naming
  it, and und saved steps on 2 of them.
- **No task changes code.** The agent only answers a question. A task
  that edits several files may differ.
- **Every answer was right,** so the test cannot show which setup makes
  fewer mistakes. Harder tasks are needed for that.
- **NestJS is well known.** The model may know parts of it from its
  training. It still looked the answers up: no run answered without a
  tool call.
- **A mistake of ours.** The first answer list for one task was wrong:
  it named two files that use an enum only inside tests, and the task
  asks for files outside of tests. All six runs of that task disagreed
  with our list, and they were right. We corrected the list and checked
  the recorded runs again. No run was repeated.

## Run it yourself

It needs git, Python 3.9 or newer, Claude Code (signed in) and a built
`und`. Every run is a real agent session that is paid from your own
account, so it is started by hand and never by CI.

```sh
cargo build --release -p und-cli
python3 bench/measure.py --und target/release/und --out /tmp/und-bench --repeats 2
```

The script downloads both projects at their fixed commits, removes their
own instructions for agents (`CLAUDE.md`, `AGENTS.md`), and starts each
agent without the settings, plugins and instructions of your own Claude
Code. It prints the tables above and writes one line per run to
`runs.jsonl`. The lines of this measurement are in
[`bench/results/2026-11-30/runs.jsonl`](../bench/results/2026-11-30/runs.jsonl).
A run that is already recorded in the `--out` folder is not made again.
