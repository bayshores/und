#!/usr/bin/env python3
"""Measures und against an agent that only reads and searches.

It runs the tasks in `tasks.json` with a real coding agent (Claude Code,
without a window) in up to three setups, and records for each run: was
the answer right, how many tool calls, how many tokens.

  search     the agent has only the tools Read, Grep and Glob
  und        the same, plus und's tools (`und mcp`) and the note that
             `und agents-note --write` writes for a project's AGENTS.md
             or CLAUDE.md, given to the agent as added instructions
  und+list   the same as `und`, plus the `und pack` list added to the
             prompt (what the plugin's setting does)

This costs money: every run is a real agent session, paid from your own
Claude account. It is started by hand and never by CI.

    python3 bench/measure.py --und target/release/und --out /tmp/und-bench

Needs: python 3.9 or newer, git, the `claude` program (Claude Code,
signed in), and a built `und`. Nothing else: no package to install.

The answers are checked by this script, not by a model: a run is right
when the line `ANSWER:` at its end names every item in the task's
`expect` list and none in its `reject` list.
"""

import argparse
import concurrent.futures
import json
import pathlib
import shutil
import statistics
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ARMS = ["search", "und", "und+list"]
SEARCH_TOOLS = "Read,Grep,Glob"

# The same closing words in every setup, so the check can find the answer.
ASK = (
    "{prompt}\n\n"
    "Answer from the code of the project in the current folder. Do not guess: "
    "look it up. End with one line that starts with `ANSWER:` and names every "
    "file path, class or name the question asks for."
)

# Files that would give an agent instructions of the project's own.
# They are removed, so that every setup starts the same.
INSTRUCTION_FILES = ["CLAUDE.md", "AGENTS.md", ".claude", ".mcp.json", ".git"]


def sh(args, cwd=None, text=None):
    done = subprocess.run(
        args, cwd=cwd, input=text, capture_output=True, text=True, check=False
    )
    if done.returncode != 0:
        sys.exit(f"`{' '.join(map(str, args))}` failed:\n{done.stderr.strip()}")
    return done.stdout


def fetch(name, project, work):
    """The project's files at its fixed commit, without its git folder."""
    base = work / "src" / name
    if base.exists():
        return base
    base.mkdir(parents=True)
    sh(["git", "init", "-q"], cwd=base)
    sh(["git", "remote", "add", "origin", project["url"]], cwd=base)
    sh(["git", "fetch", "-q", "--depth", "1", "origin", project["commit"]], cwd=base)
    sh(["git", "checkout", "-q", "FETCH_HEAD"], cwd=base)
    for entry in INSTRUCTION_FILES:
        path = base / entry
        if path.is_dir():
            shutil.rmtree(path)
        elif path.exists():
            path.unlink()
    return base


def prepare(name, arm, base, work, und):
    """One copy of the project for one setup, and the note about und's
    map for the setups that have und."""
    copy = work / "copies" / f"{name}-{arm.replace('+', '-')}"
    if copy.exists():
        shutil.rmtree(copy)
    shutil.copytree(base, copy)
    note = ""
    if arm != "search":
        sh([und, "scan", "."], cwd=copy)
        # The note is taken from the file und writes it to, and is given
        # to the agent as added instructions: a run without a window does
        # not read a CLAUDE.md that this script makes.
        sh([und, "agents-note", "--write", "--path", "."], cwd=copy)
        note = (copy / "AGENTS.md").read_text()
        (copy / "AGENTS.md").unlink()
        if "und: start" not in note:
            sys.exit("und did not write its note")
    return copy, note


def code_files(folder):
    ends = {".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".go"}
    return sum(
        1
        for path in folder.rglob("*")
        if path.suffix in ends and path.is_file() and ".und" not in path.parts
    )


def run(task, arm, prepared, und, model, budget, transcripts, repeat):
    copy, note = prepared
    args = [
        "claude", "-p",
        "--model", model,
        # No settings, hooks, plugins or instructions of the person who runs this.
        "--setting-sources", "project",
        "--strict-mcp-config",
        "--tools", SEARCH_TOOLS,
        "--permission-mode", "dontAsk",
        "--no-session-persistence",
        "--output-format", "stream-json", "--verbose",
        "--max-budget-usd", str(budget),
    ]
    allowed = SEARCH_TOOLS
    if arm != "search":
        servers = {"mcpServers": {"und": {"command": str(und), "args": ["mcp"]}}}
        args += ["--mcp-config", json.dumps(servers)]
        args += ["--append-system-prompt", note]
        allowed += ",mcp__und"
    if arm == "und+list":
        hook = {"type": "command", "command": f'"{und}" prompt-pack --always', "timeout": 10}
        settings = {"hooks": {"UserPromptSubmit": [{"hooks": [hook]}]}}
        args += ["--settings", json.dumps(settings)]
    args += ["--allowedTools", allowed]

    # A run that is already recorded is not paid for twice: after a stop,
    # the same command goes on where it was.
    kept = transcripts / f"{task['id']}.{arm.replace('+', '-')}.{repeat}.jsonl"
    if kept.exists() and '"type":"result"' in kept.read_text().replace(" ", ""):
        out = kept.read_text()
    else:
        try:
            done = subprocess.run(
                args,
                cwd=copy,
                input=ASK.format(prompt=task["prompt"]),
                capture_output=True,
                text=True,
                timeout=900,
                check=False,
            )
            out = done.stdout
        except subprocess.TimeoutExpired as late:
            out = late.stdout.decode() if isinstance(late.stdout, bytes) else (late.stdout or "")
        kept.write_text(out)

    record = {
        "task": task["id"],
        "project": task["project"],
        "kind": task["kind"],
        "arm": arm,
        "repeat": repeat,
        "seconds": None,
        "tool_calls": 0,
        "und_calls": 0,
        "tools": {},
        "answer": "",
        "finished": False,
    }
    for line in out.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("type") == "system" and event.get("subtype") == "init":
            record["model"] = event.get("model")
        elif event.get("type") == "assistant":
            for block in event.get("message", {}).get("content", []):
                if block.get("type") == "tool_use":
                    tool = block.get("name", "?")
                    record["tool_calls"] += 1
                    record["tools"][tool] = record["tools"].get(tool, 0) + 1
                    if tool.startswith("mcp__und"):
                        record["und_calls"] += 1
        elif event.get("type") == "result":
            usage = event.get("usage") or {}
            record["finished"] = not event.get("is_error", False)
            record["answer"] = event.get("result") or ""
            record["turns"] = event.get("num_turns")
            record["seconds"] = round((event.get("duration_ms") or 0) / 1000, 1)
            record["cost_usd"] = event.get("total_cost_usd")
            record["tokens_in_new"] = usage.get("input_tokens", 0) + usage.get(
                "cache_creation_input_tokens", 0
            )
            record["tokens_in_cached"] = usage.get("cache_read_input_tokens", 0)
            record["tokens_out"] = usage.get("output_tokens", 0)
            record["tokens"] = (
                record["tokens_in_new"] + record["tokens_in_cached"] + record["tokens_out"]
            )

    # The check: every expected item is named in the closing answer.
    answer = record["answer"]
    closing = answer[answer.rfind("ANSWER:"):] if "ANSWER:" in answer else answer
    found = [item for item in task["expect"] if item.lower() in closing.lower()]
    record["found"] = len(found)
    record["expected"] = len(task["expect"])
    record["missing"] = [item for item in task["expect"] if item not in found]
    record["wrongly_named"] = [
        item for item in task.get("reject", []) if item.lower() in closing.lower()
    ]
    record["right"] = (
        record["finished"]
        and len(found) == len(task["expect"])
        and not record["wrongly_named"]
    )
    return record


def middle(values):
    values = [value for value in values if value is not None]
    return statistics.median(values) if values else 0


def table(rows, head):
    lines = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    lines += ["| " + " | ".join(str(cell) for cell in row) + " |" for row in rows]
    return "\n".join(lines)


def summary(records, sizes, tasks):
    def row(label, group):
        return [
            label,
            f"{sum(r['right'] for r in group)} of {len(group)}",
            f"{middle([r['tool_calls'] for r in group]):g}",
            f"{middle([r['und_calls'] for r in group]):g}",
            f"{middle([r.get('tokens') for r in group]):,.0f}",
            f"{middle([r.get('tokens_out') for r in group]):,.0f}",
            f"${sum(r.get('cost_usd') or 0 for r in group) / max(len(group), 1):.3f}",
            f"{middle([r.get('seconds') for r in group]):.0f} s",
        ]

    head = [
        "Setup", "Right answers", "Tool calls", "Of them und's",
        "Tokens", "Tokens written", "Price per run", "Time",
    ]
    arms = [arm for arm in ARMS if any(r["arm"] == arm for r in records)]
    parts = ["Each number is the middle value (median) of the runs, except the "
             "right answers (a count) and the price (a mean).\n",
             "### All tasks\n",
             table([row(arm, [r for r in records if r["arm"] == arm]) for arm in arms], head)]
    for name, count in sizes.items():
        group = [r for r in records if r["project"] == name]
        if group:
            parts += [f"\n### {name} ({count:,} code files)\n",
                      table([row(arm, [r for r in group if r["arm"] == arm]) for arm in arms], head)]
    parts.append("\n### Each task\n")
    rows = []
    for task in tasks:
        cells = [task["id"], task["kind"]]
        for arm in arms:
            group = [r for r in records if r["task"] == task["id"] and r["arm"] == arm]
            if not group:
                cells.append("")
                continue
            cells.append(
                f"{sum(r['right'] for r in group)}/{len(group)} right, "
                f"{middle([r['tool_calls'] for r in group]):g} calls, "
                f"{middle([r.get('tokens') for r in group]):,.0f} tokens"
            )
        rows.append(cells)
    parts.append(table(rows, ["Task", "Kind"] + arms))
    return "\n".join(parts) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--und", required=True, help="the built `und` program")
    parser.add_argument(
        "--out",
        required=True,
        help="a folder for the copies and results; a run already recorded there is not made again",
    )
    parser.add_argument("--model", default="sonnet")
    parser.add_argument("--arms", default=",".join(ARMS))
    parser.add_argument("--only", default="", help="task ids, with commas; default: all")
    parser.add_argument("--repeats", type=int, default=1)
    parser.add_argument("--at-once", type=int, default=3, help="runs at the same time")
    parser.add_argument("--budget", type=float, default=1.5, help="most dollars for one run")
    args = parser.parse_args()

    und = pathlib.Path(args.und).resolve()
    work = pathlib.Path(args.out).resolve()
    transcripts = work / "transcripts"
    transcripts.mkdir(parents=True, exist_ok=True)
    plan = json.loads((HERE / "tasks.json").read_text())
    arms = [arm for arm in args.arms.split(",") if arm in ARMS]
    only = {name for name in args.only.split(",") if name}
    tasks = [task for task in plan["tasks"] if not only or task["id"] in only]

    copies, sizes = {}, {}
    for name in sorted({task["project"] for task in tasks}):
        base = fetch(name, plan["projects"][name], work)
        sizes[name] = code_files(base)
        for arm in arms:
            copies[name, arm] = prepare(name, arm, base, work, und)
    print(f"{len(tasks)} tasks x {len(arms)} setups x {args.repeats} = "
          f"{len(tasks) * len(arms) * args.repeats} agent runs, model {args.model}", flush=True)

    jobs = [(task, arm, n) for n in range(args.repeats) for task in tasks for arm in arms]
    records = []
    with concurrent.futures.ThreadPoolExecutor(args.at_once) as pool:
        waiting = [
            pool.submit(run, task, arm, copies[task["project"], arm], und,
                        args.model, args.budget, transcripts, n)
            for task, arm, n in jobs
        ]
        for future in concurrent.futures.as_completed(waiting):
            record = future.result()
            records.append(record)
            print(f"{record['task']:20} {record['arm']:9} "
                  f"{'right' if record['right'] else 'WRONG'}  "
                  f"{record['tool_calls']:3} calls  {record.get('tokens', 0):>9,} tokens  "
                  f"${record.get('cost_usd') or 0:.3f}", flush=True)

    order = {(task["id"], arm): n for n, (task, arm, _) in enumerate(jobs)}
    records.sort(key=lambda r: (order[r["task"], r["arm"]], r["repeat"]))
    # The answers stay in the transcripts: an agent writes the full paths
    # of the computer it ran on into them.
    with open(work / "runs.jsonl", "w") as out:
        for record in records:
            kept = {key: value for key, value in record.items() if key != "answer"}
            out.write(json.dumps(kept) + "\n")
    text = summary(records, sizes, tasks)
    (work / "summary.md").write_text(text)
    print("\n" + text)
    print(f"Spent: ${sum(r.get('cost_usd') or 0 for r in records):.2f}. "
          f"Results: {work / 'runs.jsonl'} and {work / 'summary.md'}")


if __name__ == "__main__":
    main()
