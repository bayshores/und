// The building blocks of the panel on the right (the "dock"): a title
// row, and groups of rows under a small heading. Every panel uses these,
// so they all look and read the same way.

import type { ComponentChildren } from "preact";
import { CloseIcon } from "./Icons";

interface HeadProps {
  title: ComponentChildren;
  /** A short fact shown beside the title, like a kind or "2 / 6". */
  note?: string;
  /** Shown when the pointer rests on the note. */
  noteHelp?: string;
  /** What the close button does, in words. Without it there is no button. */
  closeLabel?: string;
  onClose?: () => void;
  /** One button beside the close button, like "Open". In the title row it
      is in the same place for every box, whatever the panel says below. */
  action?: { label: string; title?: string; onClick: () => void };
}

export function DockHead({ title, note, noteHelp, closeLabel, onClose, action }: HeadProps) {
  return (
    <header class="dock-head">
      <h2 class="dock-title">{title}</h2>
      {note && (
        <span class="dock-note" title={noteHelp} aria-live="polite">
          {note}
        </span>
      )}
      {action && (
        <button type="button" class="btn dock-action" title={action.title} onClick={action.onClick}>
          {action.label}
        </button>
      )}
      {onClose && (
        <button type="button" class="icon-btn" aria-label={closeLabel} title={closeLabel} onClick={onClose}>
          <CloseIcon />
        </button>
      )}
    </header>
  );
}

interface GroupProps {
  title: string;
  /** Shown when the pointer rests on the title. */
  help?: string;
  /** How many things are in the group. Shown right after the title. */
  count?: number | string;
  /** A short word that is true of the whole group. Shown on the right. */
  note?: string;
  /** Colors the title like the map's lines of that direction. */
  tone?: "uses" | "used-by";
  children?: ComponentChildren;
}

export function Group({ title, help, count, note, tone, children }: GroupProps) {
  return (
    <section class={tone ? `group group-${tone}` : "group"}>
      <h3 class="group-head" title={help}>
        <span>{title}</span>
        {count !== undefined && <span class="group-count">{count}</span>}
        {note && <span class="group-note">{note}</span>}
      </h3>
      {children}
    </section>
  );
}

/** `src/a/b.ts` gives `b.ts`. */
export function nameOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** `src/a/b.ts` gives `src/a`. A file at the top gives an empty text. */
export function dirOf(path: string): string {
  const cut = path.lastIndexOf("/");
  return cut < 0 ? "" : path.slice(0, cut);
}
