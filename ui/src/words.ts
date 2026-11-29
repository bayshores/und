// Plain-language names and explanations. The people using this may not
// know what a "class" or a "part" is, so every kind gets one sentence.

const KIND_NAMES: Record<string, string> = {
  layer: "Part",
  folder: "Folder",
  group: "Group of files",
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
  layer:
    "A part is one program of the project, like its web app or its server, or the tests, settings or documents beside them.",
  folder: "A folder of files on your disk.",
  group:
    "Files that use each other a lot. They share one box so the map stays readable. Open it to see them. On your disk they stay where they are.",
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

/** Boxes that hold files: they show how many, and open to show them. */
export function holdsFiles(kind: string): boolean {
  return kind === "layer" || kind === "folder" || kind === "group";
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
  requests: "sends requests to",
  tested_by: "tested by",
  contains: "contains",
};

/** How the same link reads from the side of the thing being used. */
const USED_BY: Record<string, string> = {
  imports: "imports this",
  calls: "calls this",
  inherits: "extends this",
  implements: "implements this",
  requests: "sends requests here",
  tested_by: "tests",
  contains: "contains this",
};

export function linkWords(kinds: string[], direction: "uses" | "used_by"): string {
  const words = direction === "uses" ? USES : USED_BY;
  return kinds.map((kind) => words[kind] ?? kind).join(", ");
}

/** The words of a line on the map, read from the box that uses the
    other: "main.rs imports and calls session/, 4 links". */
export function linkSentence(user: string, used: string, kinds: string[], links: number): string {
  // In the order of the list above: "imports and calls", not "calls and imports".
  const order = Object.keys(USES);
  const verbs = kinds
    .filter((kind) => kind !== "tested_by")
    .sort((a, b) => order.indexOf(a) - order.indexOf(b))
    .map((kind) => USES[kind] ?? kind);
  const said = verbs.length === 0 ? "uses" : verbs.length === 1 ? verbs[0] : `${verbs.slice(0, -1).join(", ")} and ${verbs[verbs.length - 1]}`;
  return `${user} ${said} ${used}` + (links > 1 ? `, ${count(links, "link")}` : "");
}
