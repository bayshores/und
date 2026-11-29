// Works out which boxes of a map hold changed code, from the server's
// list of changed files and the files that use them.

import type { Impact, View } from "./api";

/** What a box has to do with the changes. */
export interface Mark {
  /** Changed files inside this box. For a file or function: 1 or 0. */
  changed: number;
  /** Files inside that did not change but use code that did. */
  affected: number;
}

/** `layer:core|src/a/` gives the layer `core` and the folder `src/a/`. */
function groupOf(id: string): { layer: string; folder: string } {
  const [layer, folder = ""] = id.slice("layer:".length).split("|");
  return { layer, folder };
}

/** Is `id` one of `ids`, or something that contains one of them? */
function holds(id: string, ids: string[]): boolean {
  return ids.some((other) => other === id || other.startsWith(`${id}.`));
}

/** The marks for the boxes of one view. Boxes without a mark are left out. */
export function marksFor(view: View, impact: Impact): Map<string, Mark> {
  const changed = impact.changed.filter((file) => file.in_map);
  const changedSymbols = changed.flatMap((file) => file.symbols.map((symbol) => symbol.id));
  const affectedSymbols = impact.affected.flatMap((file) => file.symbols.map((symbol) => symbol.id));
  const marks = new Map<string, Mark>();

  for (const node of view.nodes) {
    let mark: Mark;
    if (node.kind === "group") {
      const inside = (file: { path: string }) => node.members?.includes(file.path) ?? false;
      mark = { changed: changed.filter(inside).length, affected: impact.affected.filter(inside).length };
    } else if (node.kind === "layer" || node.kind === "folder") {
      const { layer, folder } = groupOf(node.id);
      const inside = (file: { layer: string | null; path: string }) => file.layer === layer && file.path.startsWith(folder);
      mark = { changed: changed.filter(inside).length, affected: impact.affected.filter(inside).length };
    } else if (node.kind === "function" || node.kind === "class") {
      mark = { changed: holds(node.id, changedSymbols) ? 1 : 0, affected: holds(node.id, affectedSymbols) ? 1 : 0 };
    } else {
      mark = {
        changed: changed.some((file) => file.path === node.id) ? 1 : 0,
        affected: impact.affected.some((file) => file.path === node.id) ? 1 : 0,
      };
    }
    if (mark.changed || mark.affected) marks.set(node.id, mark);
  }
  return marks;
}

/** The words on a box's badge. */
export function markWords(mark: Mark, isGroup: boolean): string {
  if (!isGroup) return mark.changed ? "changed" : "uses changed code";
  const parts = [];
  if (mark.changed) parts.push(`${mark.changed} changed`);
  if (mark.affected) parts.push(`${mark.affected} ${mark.affected === 1 ? "uses" : "use"} changed code`);
  return parts.join(", ");
}
