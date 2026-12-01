---
name: ask
description: Answer a question about how the current project works - where something is, what calls it, what a file is for, how two parts connect - from the project's graph instead of reading the whole code. Use for "how does X work", "where is X", "what uses X", "explain this project to me".
argument-hint: <your question>
---

# Answer from the graph

Look facts up. Do not load whole files to find them.

If the und tools are there (`pack`, `about`, `find_definition`, `callers`, `callees`, `imports`, `importers`, `changes` from the und MCP server), use them: they rescan by themselves and answer in one step. Otherwise use the commands below; they give the same answers.

- `und pack "<the task or question in plain words>"` when you know no names yet: it lists the files and functions that matter, most relevant first, with the reason for each.
- `und query about <name>` is the main tool: what the thing is, its description, what it uses and what uses it. `<name>` is a function, class or file name (`add`, `Cart`, `src/math.ts`) or a full id (`src/math.ts#add`).
- `und query def|callers|callees|imports|importers <name>` answers one narrow question.
- `und tour` gives the order in which to explain the whole project.
- `und diff --since <commit>` lists what changed and what uses it.

Rules for the answer:

1. If the graph may be stale, run `und scan` first. It only re-reads changed files.
2. Read source code only for the lines a fact sheet points to (`path:start-end`), and only when the question is about how something works inside.
3. A link marked `likely` was matched by name only. Say so when you rely on it.
4. Explain in plain words, name the files, and end with the one file the user should open first. The user may have built this project with AI and never read it: do not assume they know the code.
