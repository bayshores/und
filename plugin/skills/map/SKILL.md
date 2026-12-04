---
name: map
description: Scan the current project and show the user how to open its map in the und desktop app - its parts (each program, its tests and documents), files, functions and what uses what. Use when the user wants to see, explore or understand how a codebase is put together, or asks for a project overview, architecture picture or guided tour.
---

# Open the map

The scan reads the code itself. It uses no AI and takes seconds.

1. Run `und scan` from the project folder. It builds the map, or brings it up to date.
2. Tell the user to open the project in the und desktop app: on its start screen, pick the project from the recent projects, or press "Open a folder" and choose the project folder. If they do not have the app yet, it is on the release page: https://github.com/bayshores/und/releases
3. Tell the user, in one line each:
   - The **Map** tab draws the project by its parts. Click a block to see its code.
   - The **Story** tab is a guided tour in six short stops.
   - The **Quiz** tab asks questions about the project, and the **Changes** tab shows what differs from the last commit and what uses it.

For facts in the terminal instead: `und scan` prints counts per language, `und tour` prints the tour.

If files have no description yet, offer `/und:describe`. Say what it costs first: `und enrich-plan` prints the token estimate without spending anything.
