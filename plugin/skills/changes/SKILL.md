---
name: changes
description: Show what changed in the project since a commit and which other files use the changed code, so the user knows what can break and which tests to run. Use before a commit or review, or when the user asks "what did this change affect".
argument-hint: [commit, default HEAD]
---

# What changed and what it touches

1. Run `und diff --since <commit>`. Without a commit from the user use `HEAD`, which shows work that is not committed yet. `HEAD~1` compares with the commit before the last one. No AI is used.
2. Tell the user, in plain words:
   - which files changed, and which functions inside them
   - which files did not change but use that code (these can break)
   - which tests to run (the command prints them)
3. If the user wants to see it, start `und serve` in the background and tell them to press **Show changes** on the map.

`und diff --json` gives the same facts for a script. If the command says the folder is not a git project or has no commits, pass that message on: there is no earlier version to compare with.
