// Plain-language names and explanations. The people using this may not
// know what a "class" or a "layer" is, so every kind gets one sentence.

const KIND_NAMES: Record<string, string> = {
  layer: "Layer",
  folder: "Folder",
  file: "File",
  document: "Document",
  config: "Settings file",
  function: "Function",
  class: "Class",
  method: "Method",
  interface: "Interface",
  type: "Type",
  enum: "Enum",
};

const KIND_HELP: Record<string, string> = {
  layer: "A layer is a group of files that do the same kind of job.",
  folder: "A folder of files on your disk.",
  file: "One file of source code.",
  document: "A text file for people to read, not code that runs.",
  config: "A file of settings that other tools read.",
  function: "A function is a named piece of code that does one job.",
  class: "A class bundles some data with the functions that work on it.",
  method: "A method is a function that belongs to a class.",
  interface: "An interface lists what something must provide, without the code for it.",
  type: "A type describes the shape of a piece of data.",
  enum: "An enum is a fixed list of named choices.",
};

const LANGUAGES: Record<string, string> = {
  typescript: "TypeScript",
  javascript: "JavaScript",
  python: "Python",
  rust: "Rust",
  go: "Go",
  css: "CSS",
  html: "HTML",
  json: "JSON",
  yaml: "YAML",
  toml: "TOML",
  markdown: "Markdown",
};

const KIND_PLURALS: Record<string, string> = {
  layer: "Layers",
  folder: "Folders",
  file: "Files",
  document: "Documents",
  config: "Settings files",
  function: "Functions",
  class: "Classes",
};

/** The heading for a list of things of one kind. */
export function kindPlural(kind: string): string {
  return KIND_PLURALS[kind] ?? "Contents";
}

/** The most specific word for a node: "Method" rather than "Function". */
function specific(kind: string, subkind: string | null): string {
  return subkind && KIND_NAMES[subkind] ? subkind : kind;
}

export function kindName(kind: string, subkind: string | null = null): string {
  if ((kind === "file" || kind === "config" || kind === "document") && subkind) {
    const language = LANGUAGES[subkind] ?? subkind;
    return kind === "file" ? `${language} file` : `${KIND_NAMES[kind]} (${language})`;
  }
  return KIND_NAMES[specific(kind, subkind)] ?? kind;
}

export function kindHelp(kind: string, subkind: string | null = null): string {
  return KIND_HELP[specific(kind, subkind)] ?? "";
}

/** "1 file", "3 files". */
export function count(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}

/** How a link reads from the side of the thing that uses the other. */
const USES: Record<string, string> = {
  imports: "imports",
  calls: "calls",
  inherits: "extends",
  implements: "implements",
  tested_by: "tested by",
  contains: "contains",
};

/** How the same link reads from the side of the thing being used. */
const USED_BY: Record<string, string> = {
  imports: "imports this",
  calls: "calls this",
  inherits: "extends this",
  implements: "implements this",
  tested_by: "tests",
  contains: "contains this",
};

export function linkWords(kinds: string[], direction: "uses" | "used_by"): string {
  const words = direction === "uses" ? USES : USED_BY;
  return kinds.map((kind) => words[kind] ?? kind).join(", ");
}

// ---------------------------------------------------------------------------
// Layer colors
// ---------------------------------------------------------------------------

// Each layer keeps one color on every level of the map, so "blue" always
// means the same part of the project. `h` is the hue angle and `c` is how
// strong the color is; the lightness comes from the light or dark theme.
const LAYER_TONES: Record<string, { h: number; c: number }> = {
  ui: { h: 255, c: 0.14 },
  api: { h: 300, c: 0.14 },
  middleware: { h: 340, c: 0.13 },
  service: { h: 25, c: 0.14 },
  background: { h: 55, c: 0.13 },
  external: { h: 85, c: 0.12 },
  data: { h: 150, c: 0.13 },
  core: { h: 205, c: 0.11 },
  utility: { h: 125, c: 0.12 },
  config: { h: 250, c: 0.025 },
  test: { h: 180, c: 0.1 },
  docs: { h: 70, c: 0.04 },
};

/** Inline CSS that sets a node's color from its layer. */
export function toneStyle(layerId: string | null): string {
  const tone = (layerId && LAYER_TONES[layerId]) || LAYER_TONES.core;
  return `--h:${tone.h};--c:${tone.c};`;
}

/** `layer:core|packages/` gives `core`. Other ids give `null`. */
export function layerIdOf(viewId: string | undefined): string | null {
  if (!viewId?.startsWith("layer:")) return null;
  return viewId.slice("layer:".length).split("|")[0];
}
