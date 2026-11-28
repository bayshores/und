---
name: describe
description: Add a short plain-language description to every source file of the project, and reword the guided tour, using as few AI tokens as possible. Use when the user asks for summaries or descriptions of files, or wants the map or tour explained in words.
---

# Describe the files

Files that already describe themselves in a comment at their top cost nothing. Only the rest goes to AI, as short work lists of function names. Never open the source files for this.

1. Run `und enrich-plan`. It prints how many files are pending and a token estimate, and spends nothing.
   - `0 pending`: skip to step 4.
   - More than 20,000 tokens: tell the user the number and ask before going on. `--budget <tokens>` describes the most used files first and leaves the rest.
2. Write every work list to its own file before answering any of them (the lists are numbered again after each answer is stored):
   `und enrich-plan --batch 1 > /tmp/und-list-1.txt`, then `--batch 2`, and so on for the number of AI calls the plan printed. Pass the same `--budget` if you used one.
3. Answer each list. A list holds its own instructions and the answer format.
   - 1 or 2 lists: answer them yourself. Save the JSON to a file and run `und enrich-apply --file <file>`.
   - 3 or more: give each list to one subagent, all at once. Its prompt: "Read <list file>. Follow the instructions in it. Save your JSON answer to <answer file>. Run `und enrich-apply --file <answer file>` and report the lines it prints."
   - `und enrich-apply` prints what it refused and why. Fix those entries and apply again.
4. Reword the tour (one small answer, by you):
   - `und tour --json` prints the stops worked out from the code.
   - Rewrite `title` and `text` so the stops read as one story for someone new to programming. Keep every `node` value exactly as printed. 2 to 12 stops, a title of at most 80 characters, a text of at most 600.
   - Store it: `{"tour":[{"title":"...","text":"...","node":"..."}]}` through `und enrich-apply --file <file>`.
   - To go back to the tour worked out from the code: apply `{"tour":[]}`.
5. Run `und enrich-plan` again and show the user its last line. It should read `0 pending` (or the number the budget left out).

A description is thrown away when its file changes, so running this again later only costs for the changed files.
