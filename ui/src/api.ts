// The shapes of the data the `und` server sends, and the calls that fetch it.
// These mirror the Rust structs in `crates/core/src/view.rs`.

/** One box on the map. */
export interface ViewNode {
  id: string;
  label: string;
  /** layer, folder, group, file, document, config, function or class. */
  kind: string;
  subkind: string | null;
  /** How many files or symbols are inside (1 for a leaf). */
  weight: number;
  /** The view to show when the user goes inside this box, if it has one. */
  opens: string | null;
  path: string | null;
  description: string | null;
  outside_in: number;
  outside_out: number;
  /** How many other boxes of this view use this one. */
  used_by: number;
  /** How many other boxes of this view this one uses. */
  uses: number;
  /** For a file or symbol: how many things in the whole project use it,
      not counting tests. The panel's "Used by" shows the same number. */
  users: number;
  /** True when the program starts in this box: it is, or holds, a file
      where the program starts. */
  starts: boolean;
  /** The middle of the box: `x` in box widths, `y` in rows. */
  x: number;
  y: number;
  /** For a group of files: the ids of its files. */
  members?: string[];
  /** For a place outside the view (kind `outside`): the view in which it
      is a box. That box's id is this one's without `outside:`. */
  goes_to?: string;
  /** True for a group of files whose name and description an AI wrote. */
  named_by_ai?: boolean;
}

/** A line of the map: `src` uses `dst`. It can stand for many links. */
export interface ViewEdge {
  src: string;
  dst: string;
  /** How many times `src` uses `dst`. */
  count: number;
  /** How many times `dst` uses `src` back. 0 for a one-way line. */
  back_count: number;
  /** How `src` uses `dst`, e.g. `["calls", "imports"]`. */
  kinds: string[];
  /** How `dst` uses `src` back. Empty for a one-way line. */
  back_kinds: string[];
  /** True when every link behind this line was matched by name only. */
  inferred_only: boolean;
  /** True when other lines already lead from `src` to `dst`. */
  implied: boolean;
  /** Points the line passes between its boxes: [x, y] in the units of the boxes. */
  points: [number, number][];
}

export interface Crumb {
  id: string;
  label: string;
}

export interface View {
  id: string;
  title: string;
  description: string | null;
  breadcrumb: Crumb[];
  nodes: ViewNode[];
  edges: ViewEdge[];
  /** Places outside the view that it is linked with: users in a row above,
      what it uses in a row below. */
  outside?: ViewNode[];
  /** The lines between `outside` and `nodes`. */
  outside_edges?: ViewEdge[];
}

export interface Neighbor {
  id: string;
  name: string;
  kind: string;
  path: string | null;
  edge_kind: string;
  confidence: "exact" | "inferred";
  line: number | null;
  /** True when the neighbor is a test. Tests have lists of their own. */
  test: boolean;
}

/** Everything the side panel shows about one file, function or class. */
export interface NodeDetail {
  id: string;
  kind: string;
  subkind: string | null;
  name: string;
  path: string | null;
  start_line: number | null;
  end_line: number | null;
  exported: boolean;
  signature: string | null;
  /** What the code says about itself in its own comment. */
  doc: string | null;
  /** For a file without such a comment: a description written by an AI. */
  summary: string | null;
  layer: string | null;
  home_view: string;
  opens: string | null;
  /** True when this is a test, or sits inside one. */
  test: boolean;
  uses: Neighbor[];
  used_by: Neighbor[];
}

/** The way from the start of the program to one thing. */
export interface Trace {
  /** `ok`: `steps` leads there. `not_reached`: nothing at the start leads
      there, so it may be unused. The others mean there is no way to show:
      `no_entry` (no start found), `test`, `not_code`. */
  reason: "ok" | "not_reached" | "no_entry" | "test" | "not_code";
  /** From the start to the thing, both included. */
  steps: TraceStep[];
}

export interface TraceStep {
  id: string;
  name: string;
  kind: string;
  /** The box of the current view that holds this step, if it shows it. */
  box_id: string | null;
}

export interface SearchHit {
  id: string;
  name: string;
  kind: string;
  subkind: string | null;
  path: string | null;
  line: number | null;
  home_view: string;
}

export interface Project {
  name: string | null;
  root: string;
  scanned_at: string | null;
  nodes: number;
  edges: number;
  languages: Record<string, number>;
}

/** The first page: what the project is, its parts, where it starts. */
export interface Overview {
  /** The first paragraph of the project's README, if it has one. */
  about: string | null;
  /** The file `about` was read from, like `README.md`. */
  about_from: string | null;
  /** One sentence built from the parts: "It holds a web app made with React and a server." */
  summary: string;
  files: number;
  code_files: number;
  /** The programs first, then the tests, settings and documents. */
  parts: OverviewPart[];
  /** Where each program starts. */
  starts: OverviewStart[];
}

export interface OverviewPart {
  /** The id of the part's view on the map, like `layer:web-app`. */
  id: string;
  name: string;
  line: string;
  /** The folder that holds most of its files, or "" when they are spread out. */
  folder: string;
  files: number;
  /** A program or library, not the tests, settings or documents beside them. */
  program: boolean;
  named_by_ai: boolean;
}

export interface OverviewStart {
  /** The file's path. */
  id: string;
  name: string;
  /** The name of its part, like "Server". */
  part: string;
  /** The view of the map that shows the file. */
  view: string;
  about: string | null;
}

/** One stop of the guided tour. */
export interface TourStep {
  title: string;
  text: string;
  /** Only why the tour stops here, without what the file is. May be missing. */
  why?: string;
  /** The file, function or class the stop is about, if any. */
  node: string | null;
  /** The view of the map that shows it. */
  view: string;
  /** The first stops are whole pages before the map: what the project is,
      its parts, where it starts. Missing for a stop on the map. */
  page?: "about" | "parts" | "starts";
}

export interface Tour {
  /** `generated`: worked out from the code. `ai`: worded by an AI. */
  source: "generated" | "ai";
  steps: TourStep[];
  /** The project in one short paragraph, shown at the end of the tour. */
  explain: string;
}

/** One part of a lesson: some lines of a file, and what they do. */
export interface LessonPart {
  from: number;
  to: number;
  text: string;
}

/** A function or class, named for people: `Store.save`. */
export interface ChangedSymbol {
  id: string;
  name: string;
}

/** One file that differs from the commit being compared with. */
export interface ChangedFile {
  path: string;
  status: "added" | "modified" | "deleted" | "renamed";
  layer: string | null;
  /** False for a deleted file and for files the map leaves out. */
  in_map: boolean;
  /** The functions and classes whose lines changed. */
  symbols: ChangedSymbol[];
  whole_file: boolean;
}

/** A file that did not change but uses something that did. */
export interface AffectedFile {
  path: string;
  layer: string | null;
  /** Its functions and classes that use changed code. */
  symbols: ChangedSymbol[];
  /** The changed functions and classes it uses. */
  uses: ChangedSymbol[];
  /** The changed files it imports. */
  imports: string[];
}

export interface Impact {
  since: string;
  changed: ChangedFile[];
  affected: AffectedFile[];
  tests: string[];
}

/** The changes, or the reason there are none to show (no git, no such commit). */
export type ImpactAnswer = Impact | { error: string };

/** One question of Rehearse, with its answer. */
export interface Question {
  /** `calls`, `called_by`, `defined_in`, `imports` or `affected`. */
  kind: string;
  prompt: string;
  choices: { label: string; id: string }[];
  /** Which of `choices` is right, counted from 0. */
  answer: number;
  /** The fact behind the answer, with where to see it in the code. */
  explanation: string;
  /** The thing the question is about, and the view of the map showing it. */
  node: string;
  view: string;
}

/**
 * A saved copy of the map (the file `und export --format html` writes)
 * has no server to ask. Its data is in the page itself, under this name.
 */
interface Bundle {
  project: Project;
  overview: Overview;
  views: Record<string, View>;
  nodes: Record<string, NodeDetail>;
  search: SearchHit[];
  tour: Tour;
  questions: Question[];
  lessons: Record<string, LessonPart[]>;
}

const bundle = (globalThis as { __UND__?: Bundle }).__UND__ ?? null;

/** True in a saved copy of the map: there is no `und` program behind it. */
export const saved = bundle !== null;

/** The same order of results as the server's search (`view.rs`). */
function searchBundle(all: SearchHit[], text: string): SearchHit[] {
  const query = text.trim().toLowerCase();
  if (!query) return [];
  const scored: [number, SearchHit][] = [];
  for (const hit of all) {
    const name = hit.name.toLowerCase();
    const score =
      name === query ? 0 : name.startsWith(query) ? 1 : name.includes(query) ? 2 : hit.id.toLowerCase().includes(query) ? 3 : -1;
    if (score >= 0) scored.push([score, hit]);
  }
  scored.sort(
    ([a, x], [b, y]) => a - b || x.name.length - y.name.length || (x.id < y.id ? -1 : x.id > y.id ? 1 : 0),
  );
  return scored.slice(0, 30).map(([, hit]) => hit);
}

/** The questions of a saved copy not asked yet, in the order to ask them. */
let unasked: Question[] = [];

/** Five questions of a saved copy. All are asked once before one repeats. */
function nextQuestions(all: Question[]): Question[] {
  const count = Math.min(5, all.length);
  if (unasked.length < count) {
    unasked = [...all];
    for (let i = unasked.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [unasked[i], unasked[j]] = [unasked[j], unasked[i]];
    }
  }
  return unasked.splice(0, count);
}

/** Fetch JSON from the server. `null` means the server has no such thing. */
async function get<T>(endpoint: string, params: Record<string, string> = {}): Promise<T | null> {
  const query = new URLSearchParams(params).toString();
  const response = await fetch(`api/${endpoint}${query ? `?${query}` : ""}`);
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`The server answered ${response.status}`);
  return (await response.json()) as T;
}

const server = {
  project: () => get<Project>("project"),
  overview: () => get<Overview>("overview"),
  view: (id: string) => get<View>("view", { id }),
  node: (id: string) => get<NodeDetail>("node", { id }),
  search: (q: string) => get<SearchHit[]>("search", { q }),
  /** The way from the start of the program to `to`, with the boxes of `view` it passes. */
  route: (to: string, view: string) => get<Trace>("route", { to, view }),
  tour: () => get<Tour>("tour"),
  lesson: (path: string) => get<LessonPart[]>("lesson", { path }),
  /** Five new questions each time. */
  rehearse: () => get<Question[]>("rehearse"),
  impact: (since: string) => get<ImpactAnswer>("impact", { since }),
  source: (path: string) => get<{ path: string; text: string }>("source", { path }),
};

/** Answers from the data inside a saved copy of the map. */
function fromBundle(data: Bundle): typeof server {
  const answer = <T>(value: T | undefined): Promise<T | null> => Promise.resolve(value ?? null);
  return {
    project: () => answer(data.project),
    overview: () => answer(data.overview),
    view: (id) => answer(data.views[id]),
    node: (id) => answer(data.nodes[id]),
    search: (q) => answer(searchBundle(data.search, q)),
    // Finding the way needs the whole graph, which a saved copy does not hold.
    route: () => Promise.resolve(null),
    tour: () => answer(data.tour),
    lesson: (path) => answer(data.lessons[path]),
    rehearse: () => answer(nextQuestions(data.questions)),
    impact: () => answer({ error: "A saved copy of the map cannot show changes. Run und serve in the project folder." }),
    // A saved copy holds names, descriptions and links, but no source code.
    source: () => Promise.resolve(null),
  };
}

export const api = bundle ? fromBundle(bundle) : server;
