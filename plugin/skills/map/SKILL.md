---
name: map
description: Scan the current project and open its map in the browser - its parts (each program, its tests and documents), files, functions and what uses what. Use when the user wants to see, explore or understand how a codebase is put together, or asks for a project overview, architecture picture or guided tour.
---

# Open the map

The scan reads the code itself. It uses no AI and takes seconds.

1. Start the map in the background (Bash with `run_in_background`), from the project folder:
   `und serve`
2. Read the line `The map is at http://127.0.0.1:<port>/` from its output and give the user that address. Their browser opens by itself.
3. Tell the user, in one line each:
   - The first time, the map opens on a few steps: what the project is, its parts, and where each program starts. **See it on the map** goes on with the tour on the map, to what happens when someone uses it, and ends with the project in one paragraph.
   - Click a box to see what it is. Click it again to go inside.
   - **Show changes** marks what differs from the last commit and what uses it.

For facts in the terminal instead: `und scan` prints counts per language, `und tour` prints the tour.

If files have no description yet, offer `/und:describe`. Say what it costs first: `und enrich-plan` prints the token estimate without spending anything.
