---
name: share
description: Save the map of the project in a form other people can open or see: one web page that works without internet, a picture for the README, a Mermaid diagram GitHub draws by itself, or an Understand-Anything knowledge-graph.json. Use when the user wants to share, publish or show the map, or add an architecture picture to their README.
argument-hint: [html | svg | mermaid | ua-json]
---

# Share the map

Pick the format from what the user wants. No AI is used by any of them.

| The user wants | Run | What they get |
|---|---|---|
| to send the whole map to someone | `und export --format html` | `und-map.html` in the project folder. It opens in any browser, also without internet. It holds names, descriptions and links, but no source code. |
| a picture in the README | `und export --format svg` | `und-map.svg` in the project folder, and the one line to paste into `README.md`. |
| a diagram GitHub draws by itself | `und export --format mermaid` | a `mermaid` block, printed. Paste it into `README.md`. |
| the Understand-Anything format | `und export --format ua-json` | `knowledge-graph.json` in the project folder. |

`--out <file>` writes somewhere else.

For the README: offer to add the printed line or block to `README.md` under a heading such as "How the code is organized", and add it only after the user says yes. Run the command again after big changes to the code, because the picture does not update by itself.

Before the user sends `und-map.html` to someone outside their team, tell them it shows the names of their files and functions and every description.
