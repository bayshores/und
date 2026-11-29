// The panel on the right. With nothing selected it says what is worth
// knowing about the current view. With a box selected it shows that one thing: where it
// lives, what it uses and what uses it.

import { useEffect, useState } from "preact/hooks";
import { api, type LessonPart, type Neighbor, type NodeDetail, type Project, type Trace, type View, type ViewNode } from "./api";
import { Coded } from "./Coded";
import { dirOf, DockHead, Group, nameOf } from "./Dock";
import { count, holdsFiles, kindHelp, kindName, linkWords } from "./words";

interface Props {
  view: View;
  /** The project, for the facts shown on its top view. */
  project: Project | null;
  /** The id of the selected thing, if any. */
  selected: string | null;
  /** The selected box, when it is drawn in the current view. */
  node: ViewNode | null;
  /** Details from the server. Layers and folders have none. */
  detail: NodeDetail | null;
  /** The way from the start of the program to the selected thing. */
  trace: Trace | null;
  onSelect: (id: string | null) => void;
  onOpen: (viewId: string) => void;
  /** Go to wherever a file, function or class is drawn, and select it. */
  onGoTo: (id: string) => void;
  /** Show another view with one of its boxes selected. */
  onVisit: (viewId: string, selected: string) => void;
}

const CLEAR = "Clear the selection";

const GROUP_AI_HELP =
  "An AI named this group and wrote this from the names and descriptions of its files. Both are thrown away when a file joins or leaves the group.";

function isGroup(node: ViewNode): boolean {
  return holdsFiles(node.kind);
}

export function Panel(props: Props) {
  const { selected, node, detail, onSelect } = props;
  if (!selected) return <Outline {...props} />;
  if (detail && detail.id === selected) return <Details {...props} detail={detail} />;
  if (node && node.kind === "outside") return <OutsideDetails {...props} node={node} />;
  if (node && isGroup(node)) return <GroupDetails {...props} node={node} />;
  return (
    <div class="dock-pane">
      <DockHead title="Loading…" closeLabel={CLEAR} onClose={() => onSelect(null)} />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Nothing selected: what is worth knowing about this view
// ---------------------------------------------------------------------------

/** How many rows a list shows before "Show all". */
const FEW = 5;

const UNUSED_HELP =
  "No code that ünd read uses these. Code can still be run in ways ünd does not read, like by a web address, a plugin, a command or a test tool.";

/** Code files that tools read, not other code: `vite.config.ts`,
    `eslint.config.js`, `.prettierrc.js`, `setup.py`, `conftest.py`. */
const TOOL_FILE =
  /(\.config\.\w+$)|(^\.\w+rc\.\w+$)|(^(eslint|vite|vitest|tailwind|postcss|jest|babel|webpack|rollup|prettier|tsup|playwright|svelte|astro|next|nuxt)\b)|(^(setup|conftest|manage|noxfile|tasks|fabfile|gulpfile|gruntfile)\.\w+$)/i;

/** Parts whose files are run by hand or by tools, never used by code. */
const NOT_USED_BY_CODE = ["layer:test", "layer:config", "layer:docs", "layer:scripts"];

/** The words of a row: what the box itself says. */
function rowName(node: ViewNode): string {
  return isGroup(node) ? node.label : nameOf(node.label);
}

/** A short list of boxes of the view. A click selects the box on the map. */
function BoxList({ title, help, nodes, onSelect }: { title: string; help?: string; nodes: ViewNode[]; onSelect: (id: string) => void }) {
  const [all, setAll] = useState(false);
  if (nodes.length === 0) return null;
  const shown = all ? nodes : nodes.slice(0, FEW);
  return (
    <Group title={title} help={help} count={nodes.length > FEW ? nodes.length : undefined}>
      <ul class="rows">
        {shown.map((node) => (
          <li key={node.id}>
            <button type="button" class="row" onClick={() => onSelect(node.id)}>
              <span class="row-main">
                <span class="row-name">{rowName(node)}</span>
              </span>
            </button>
          </li>
        ))}
        {!all && nodes.length > FEW && (
          <li>
            <button type="button" class="row row-more" onClick={() => setAll(true)}>
              <span class="row-main">Show all {nodes.length}</span>
            </button>
          </li>
        )}
      </ul>
    </Group>
  );
}

/** The few things a newcomer should know about the view, instead of a
    list of the boxes the map already shows. */
function Outline({ view, project, onSelect }: Props) {
  const starts = view.nodes.filter((node) => node.starts);
  // The files, functions and classes the most other code uses.
  const most = view.nodes
    .filter((node) => !isGroup(node) && node.users > 0)
    .sort((a, b) => b.users - a.users || a.label.localeCompare(b.label))
    .slice(0, 3);
  // Files that are entered from outside are never used by other code:
  // the front doors of programs and libraries, and scripts run by hand.
  const door = (node: ViewNode) =>
    /^(lib|main|index|mod|__init__|__main__|build)\.\w+$/.test(nameOf(node.label)) ||
    TOOL_FILE.test(nameOf(node.label)) ||
    node.subkind === "shell" ||
    node.subkind === "bash";
  const code = (node: ViewNode) =>
    (node.kind === "file" && !door(node)) || node.kind === "function" || node.kind === "class";
  // Tests, settings, documents and scripts are not used by code on purpose.
  const unused = NOT_USED_BY_CODE.some((part) => view.id === part || view.id.startsWith(`${part}|`))
    ? []
    : view.nodes.filter((node) => code(node) && node.users === 0 && !node.starts).sort((a, b) => a.label.localeCompare(b.label));
  const languages = Object.entries(project?.languages ?? {}).sort((a, b) => b[1] - a[1]);
  return (
    <div class="dock-pane">
      {/* The breadcrumb names the project and the view already. */}
      <DockHead title={view.id === "root" ? "In this project" : "In this view"} />
      {view.id === "root" ? (
        languages.length > 0 && (
          <p class="dock-text">
            {count(languages.reduce((sum, [, files]) => sum + files, 0), "file")} of code:{" "}
            {languages.map(([language, files]) => `${kindName("file", language).replace(/ file$/, "")} ${files}`).join(", ")}.
          </p>
        )
      ) : (
        view.description && (
          <p class="dock-text">
            <Coded text={view.description} />
          </p>
        )
      )}
      <BoxList title="Starts here" help="Where the program starts, or the part that holds it." nodes={starts} onSelect={onSelect} />
      <BoxList title="Most used" help="Used by more of the project than anything else here." nodes={most} onSelect={onSelect} />
      <BoxList title="Nothing uses these" help={UNUSED_HELP} nodes={unused} onSelect={onSelect} />
    </div>
  );
}

// ---------------------------------------------------------------------------
// A layer or a folder
// ---------------------------------------------------------------------------

function GroupDetails({ node, onSelect, onOpen, onGoTo }: Props & { node: ViewNode }) {
  const members = node.members ?? [];
  return (
    <div class="dock-pane">
      <DockHead
        title={node.label}
        note={kindName(node.kind)}
        noteHelp={kindHelp(node.kind)}
        closeLabel={CLEAR}
        onClose={() => onSelect(null)}
        action={node.opens ? { label: "Open", title: "Show what is inside", onClick: () => onOpen(node.opens!) } : undefined}
      />
      <div class="dock-body">
        {/* Unless an AI wrote it, a group's description only names some of the files listed below. */}
        {node.description && (members.length === 0 || node.named_by_ai) && (
          <p>
            <Coded text={node.description} />
            {node.named_by_ai && (
              <span class="faint" title={GROUP_AI_HELP}>
                {" "}
                AI-written
              </span>
            )}
          </p>
        )}
      </div>
      {members.length > 0 && (
        <Group title="Files" count={members.length}>
          <ul class="rows">
            {members.map((id) => (
              <li key={id}>
                <button type="button" class="row" onClick={() => onGoTo(id)}>
                  <span class="row-main">
                    <span class="row-name">{nameOf(id)}</span>
                    <span class="row-dir">{dirOf(id)}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </Group>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// A place outside the view
// ---------------------------------------------------------------------------

const OUTSIDE_HELP = "A part of the project that this view does not show, linked with boxes here.";

/** A place outside the view: which boxes here it uses, which use it, and
    a way to go there. */
function OutsideDetails({ view, node, onSelect, onVisit }: Props & { node: ViewNode }) {
  const edges = view.outside_edges ?? [];
  const label = (id: string) => {
    const box = view.nodes.find((candidate) => candidate.id === id);
    return box ? (isGroup(box) ? box.label : nameOf(box.label)) : id;
  };
  // A line runs the stronger way; its back count is the other way.
  const uses: [string, string[]][] = [];
  const usedBy: [string, string[]][] = [];
  for (const edge of edges) {
    if (edge.src === node.id) {
      uses.push([edge.dst, edge.kinds]);
      if (edge.back_count > 0) usedBy.push([edge.dst, edge.back_kinds]);
    } else if (edge.dst === node.id) {
      usedBy.push([edge.src, edge.kinds]);
      if (edge.back_count > 0) uses.push([edge.src, edge.back_kinds]);
    }
  }
  const list = (title: string, rows: [string, string[]][], direction: "uses" | "used_by") =>
    rows.length > 0 && (
      <Group title={title} count={rows.length} tone={direction === "uses" ? "uses" : "used-by"}>
        <ul class="rows">
          {rows.map(([id, kinds]) => (
            <li key={id}>
              <button type="button" class="row" onClick={() => onSelect(id)}>
                <span class="row-main">
                  <span class="row-name">{label(id)}</span>
                </span>
                <span class="row-note">{linkWords(kinds, direction)}</span>
              </button>
            </li>
          ))}
        </ul>
      </Group>
    );
  return (
    <div class="dock-pane">
      <DockHead
        title={node.label}
        note="Outside this view"
        noteHelp={OUTSIDE_HELP}
        closeLabel={CLEAR}
        onClose={() => onSelect(null)}
        action={
          node.goes_to
            ? { label: "Go there", onClick: () => onVisit(node.goes_to!, node.id.slice("outside:".length)) }
            : undefined
        }
      />
      {!node.goes_to && node.description && <p class="dock-text">{node.description}</p>}
      {list("Uses here", uses, "uses")}
      {list("Used by here", usedBy, "used_by")}
    </div>
  );
}

// ---------------------------------------------------------------------------
// A file, function or class
// ---------------------------------------------------------------------------

const AI_HELP = "An AI wrote this from the names in the file. It is thrown away when the file changes.";

function Details({ view, detail, trace, onSelect, onOpen, onGoTo }: Props & { detail: NodeDetail }) {
  const hasLines = detail.start_line !== null && detail.end_line !== null;
  const isCode = detail.kind === "function" || detail.kind === "class";
  const help =
    kindHelp(detail.kind, detail.subkind) +
    (isCode && detail.exported ? " Other files are allowed to use this one (it is exported)." : "");
  // A file is named in the title, so only its folder is left to say.
  // A function or class also needs its file and lines.
  const where = !detail.path
    ? ""
    : isCode
      ? detail.path + (hasLines ? `:${detail.start_line}-${detail.end_line}` : "")
      : dirOf(detail.path);
  const canOpen = detail.opens && detail.opens !== view.id;
  const text = detail.doc ?? detail.summary;
  // A link to a test is not "using" the test, so tests get their own lists.
  const isTest = (link: Neighbor) => link.edge_kind === "tested_by";
  return (
    <div class="dock-pane">
      <DockHead
        title={detail.name}
        note={kindName(detail.kind, detail.subkind)}
        noteHelp={help}
        closeLabel={CLEAR}
        onClose={() => onSelect(null)}
        action={canOpen ? { label: "Open", title: "Show what is inside", onClick: () => onOpen(detail.opens!) } : undefined}
      />
      {(where || text || detail.signature) && (
        <div class="dock-body">
          {where && <p class="where">{where}</p>}
          {text && (
            <p>
              <Coded text={text} />
              {!detail.doc && (
                <span class="faint" title={AI_HELP}>
                  {" "}
                  AI-written
                </span>
              )}
            </p>
          )}
          {detail.signature && <pre class="signature">{detail.signature}</pre>}
        </div>
      )}
      <FromStart trace={trace} detail={detail} onGoTo={onGoTo} />
      {/* A test file uses the code it tests: that code is listed under "Checks" only.
          On a test, an empty "Uses" or "Used by" is left out: what it uses is under "Checks". */}
      <Links
        title="Uses"
        list={detail.uses.filter((link) => !isTest(link) && !detail.used_by.some((other) => isTest(other) && other.id === link.id))}
        direction="uses"
        onGoTo={onGoTo}
        hideEmpty={detail.test}
      />
      {/* Tests that use this are listed under "Tested by", not here too. */}
      <Links
        title="Used by"
        list={detail.used_by.filter((link) => !isTest(link) && (!link.test || detail.test))}
        direction="used_by"
        onGoTo={onGoTo}
        hideEmpty={detail.test}
      />
      <Links title="Tested by" list={detail.uses.filter(isTest)} direction="uses" onGoTo={onGoTo} tests />
      {/* On a test: the code it checks. */}
      <Links title="Checks" list={detail.used_by.filter(isTest)} direction="used_by" onGoTo={onGoTo} tests />
      {isCode && detail.path && hasLines && <Source path={detail.path} from={detail.start_line!} to={detail.end_line!} />}
      {detail.kind === "document" && detail.path && <Source path={detail.path} from={1} to={DOCUMENT_LINES} title="First lines" />}
      {detail.kind === "file" && detail.path && <Lesson path={detail.path} />}
    </div>
  );
}

const START_HELP =
  "The shortest chain of files that use each other, from the file where the program starts. The map lights it.";

/** The way from the start of the program to this thing, as one line of
    links. It ends in "this file", because the title already names it. */
function FromStart({ trace, detail, onGoTo }: { trace: Trace | null; detail: NodeDetail; onGoTo: (id: string) => void }) {
  if (!trace) return null;
  if (trace.reason === "not_reached") {
    return (
      <Group title="From the start" help={START_HELP}>
        <p class="group-text">
          ünd found no code that leads here from where the program starts. It may be started another way, like by a web address, a timer or another program.
        </p>
      </Group>
    );
  }
  const steps = trace.steps;
  if (trace.reason !== "ok" || steps[steps.length - 1]?.id !== detail.id) return null;
  return (
    <Group title="From the start" help={START_HELP}>
      <p class="group-text">
        {steps.length === 1
          ? "The program starts here."
          : steps.map((step, index) =>
              index === steps.length - 1 ? (
                <span key={step.id}>this {kindName(detail.kind, detail.subkind).toLowerCase().replace(/^\w+ file$/, "file")}</span>
              ) : (
                <span key={step.id}>
                  <button type="button" class="text-link" onClick={() => onGoTo(step.id)}>
                    {step.name}
                  </button>
                  <span class="trace-arrow" aria-label="uses">
                    {" → "}
                  </span>
                </span>
              ),
            )}
      </p>
    </Group>
  );
}

interface Linked {
  neighbor: Neighbor;
  kinds: string[];
  /** True when every link to this neighbor was matched by name only. */
  guess: boolean;
}

/** The server sends one row per link. Show each neighbor once. */
function groupLinks(list: Neighbor[]): Linked[] {
  const byId = new Map<string, Linked>();
  for (const neighbor of list) {
    const guess = neighbor.confidence === "inferred";
    const seen = byId.get(neighbor.id);
    if (!seen) {
      byId.set(neighbor.id, { neighbor, kinds: [neighbor.edge_kind], guess });
    } else {
      if (!seen.kinds.includes(neighbor.edge_kind)) seen.kinds.push(neighbor.edge_kind);
      seen.guess = seen.guess && guess;
    }
  }
  return [...byId.values()];
}

const SHORT_LIST = 8;

const LIKELY_HELP = "Matched by name only, so this link is likely but not certain.";

interface LinksProps {
  title: string;
  list: Neighbor[];
  direction: "uses" | "used_by";
  onGoTo: (id: string) => void;
  /** A list of tests: the title already says how they are linked, and an
      empty list is left out. */
  tests?: boolean;
  /** Leave the list out when it is empty. */
  hideEmpty?: boolean;
}

function Links(props: LinksProps) {
  const [all, setAll] = useState(false);
  const linked = groupLinks(props.list);
  if ((props.tests || props.hideEmpty) && linked.length === 0) return null;
  const shown = all ? linked : linked.slice(0, SHORT_LIST);
  // The words on the right of a row, like "imports this, likely".
  const noteOf = ({ kinds, guess }: Linked) =>
    [props.tests ? "" : linkWords(kinds, props.direction), guess ? "likely" : ""].filter(Boolean).join(", ");
  // When every row would say the same words, they are said once, on top.
  const first = linked.length > 0 ? noteOf(linked[0]) : "";
  const same = linked.length > 1 && linked.every((link) => noteOf(link) === first);
  return (
    <Group
      title={props.title}
      count={linked.length}
      note={same ? first : undefined}
      help={same && first.includes("likely") ? LIKELY_HELP : undefined}
      tone={props.tests ? undefined : props.direction === "uses" ? "uses" : "used-by"}
    >
      <ul class="rows">
        {shown.map((link) => {
          const { neighbor, guess } = link;
          const note = same ? "" : noteOf(link);
          // A file is named by its own name, so only its folder is added.
          // A function is named `Store.save`, so its whole file is added.
          const path = neighbor.path ?? "";
          const beside = path.endsWith(`/${neighbor.name}`) || path === neighbor.name ? dirOf(path) : path;
          return (
            <li key={neighbor.id}>
              <button type="button" class="row" onClick={() => props.onGoTo(neighbor.id)}>
                <span class="row-main">
                  <span class="row-name">{neighbor.name}</span>
                  {beside && <span class="row-dir">{beside}</span>}
                </span>
                {note && (
                  <span class="row-note" title={guess ? LIKELY_HELP : undefined}>
                    {note}
                  </span>
                )}
              </button>
            </li>
          );
        })}
      </ul>
      {!all && linked.length > SHORT_LIST && (
        <button type="button" class="row row-all" onClick={() => setAll(true)}>
          Show all {linked.length}
        </button>
      )}
    </Group>
  );
}

/** Lines of code with their line numbers. */
function Lines({ lines, from }: { lines: string[]; from: number }) {
  return (
    <pre class="source" style={`counter-reset: line ${from - 1}`}>
      {lines.map((line, index) => (
        <span key={index} class="line">
          {line || " "}
        </span>
      ))}
    </pre>
  );
}

/** A walk through one file, part by part, if an AI has written one. */
function Lesson({ path }: { path: string }) {
  const [parts, setParts] = useState<LessonPart[] | null>(null);
  const [lines, setLines] = useState<string[]>([]);

  useEffect(() => {
    let alive = true;
    setParts(null);
    api
      .lesson(path)
      .then((lesson) => {
        if (!alive || !lesson) return;
        setParts(lesson);
        return api.source(path).then((file) => alive && file && setLines(file.text.split("\n")));
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [path]);

  if (!parts) return null;
  return (
    <Group title="Walk-through" help={AI_HELP} note="AI-written">
      <ol class="lesson">
        {parts.map((part) => (
          <li key={part.from}>
            <p>{part.text}</p>
            {lines.length > 0 ? (
              <Lines lines={lines.slice(part.from - 1, part.to)} from={part.from} />
            ) : (
              // A saved copy of the map has no source code to show.
              <p class="where">
                lines {part.from}-{part.to}
              </p>
            )}
          </li>
        ))}
      </ol>
    </Group>
  );
}

const SHORT_SOURCE = 40;
/** How much of a document its panel shows. */
const DOCUMENT_LINES = 30;

/** The lines of code of one function or class. */
function Source({ path, from, to, title = "Code" }: { path: string; from: number; to: number; title?: string }) {
  const [lines, setLines] = useState<string[] | null>(null);
  const [all, setAll] = useState(false);

  useEffect(() => {
    let alive = true;
    setLines(null);
    setAll(false);
    api
      .source(path)
      .then((file) => alive && file && setLines(file.text.split("\n").slice(from - 1, to)))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [path, from, to]);

  if (!lines) return null;
  return (
    <Group title={title} count={lines.length > SHORT_SOURCE ? `${lines.length} lines` : undefined}>
      <div class="group-body">
        <Lines lines={all ? lines : lines.slice(0, SHORT_SOURCE)} from={from} />
      </div>
      {!all && lines.length > SHORT_SOURCE && (
        <button type="button" class="row row-all" onClick={() => setAll(true)}>
          Show all {lines.length} lines
        </button>
      )}
    </Group>
  );
}
