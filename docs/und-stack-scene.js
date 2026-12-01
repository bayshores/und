/**
 * @schema 2.11
 * @input view: enum("building", "floor", "file", "flat", "grid") = "building"
 * @input mode: enum("idle", "selected", "story", "quiz", "answered", "changes", "live") = "selected"
 * @input theme: enum("dark", "light") = "dark"
 * @input focus: number = 1
 * @input build: number = 1
 * @input yaw: number = 32
 * @input tilt: number = 27
 * @input callouts: boolean = true
 * @input labels: boolean = true
 * @input test: boolean = false
 */

// The Stack: the codebase drawn as a building. Design mock for docs/und-redesign.pen.
// It uses only what GPUI 0.2.2 can paint: flat or 2-color polygons, strokes, upright text.
// Floors = a file's job. Blocks = files (footprint = lines of code, height = files that use it).
// Bands along a floor = steps from the start file. The same band has the same place on every floor.

const I = pencil.input;
const LIGHT = I.theme === "light";
const C = LIGHT
  ? {
      slabTop: "#FFFFFFA6", slabStroke: "#14171F2E", slabFront: "#14171F1F", slabLeft: "#14171F14", slabHi: "#FFFFFF",
      top: "#FFFFFF", front: ["#E9E5DC", "#D9D4C8"], left: ["#DAD5CA", "#C8C2B5"], edge: "#14171F3D", grid: "#14171F0D", lane: "#14171F33", band: "#14171F0B", pane: "#FFFFFFC4", paneStroke: "#14171F42", rowFill: "#FFFFFF", rowStroke: "#14171F1F",
      t1: "#14171F", t2: "#454E5E", t3: "#5E6778", accent: "#2563EB", incoming: "#C27803",
      good: "#15803D", bad: "#DC2626", chip: "#FAF8F4", chipStroke: "#14171F38", rest: "#14171F1A",
      selTop: "#BFD4FB", selFront: ["#9DBBF4", "#7FA3EC"], selLeft: ["#86A8EC", "#6C92E0"],
    }
  : {
      slabTop: "#FFFFFF0B", slabStroke: "#FFFFFF2B", slabFront: "#FFFFFF17", slabLeft: "#FFFFFF0D", slabHi: "#FFFFFF5C",
      top: "#3A3D4E", front: ["#2C2E3C", "#1C1D27"], left: ["#21222D", "#15161D"], edge: "#FFFFFF42", grid: "#FFFFFF0A", lane: "#FFFFFF2E", band: "#FFFFFF0B", pane: "#FFFFFF12", paneStroke: "#FFFFFF42", rowFill: "#FFFFFF07", rowStroke: "#FFFFFF16",
      t1: "#F4F6FA", t2: "#C0C8D6", t3: "#929BAD", accent: "#6BA8EB", incoming: "#E5B567",
      good: "#8FD19E", bad: "#E0443E", chip: "#15161F", chipStroke: "#FFFFFF36", rest: "#FFFFFF16",
      selTop: "#3F6592", selFront: ["#2C486B", "#1B2C43"], selLeft: ["#223853", "#142133"],
    };

const FLOORS = ["Starts & Shell", "Screens", "Shared Pieces", "Data & Helpers"];
// Each floor has a quiet tint, so a block shows which floor it stands on even when floors overlap.
const mix = (a, b, k) => "#" + [1, 3, 5].map((i) => Math.round(parseInt(a.slice(i, i + 2), 16) * (1 - k) + parseInt(b.slice(i, i + 2), 16) * k).toString(16).padStart(2, "0")).join("");
const FLOOR_HUE = LIGHT ? ["#7C5CD6", "#C7487A", "#1F9E8E", "#5E6C8A"] : ["#B5A2F0", "#E79BB6", "#6FCFC0", "#9AA6BF"];
const FLOOR_TOP = FLOOR_HUE.map((h) => mix(C.top, h, LIGHT ? 0.22 : 0.3));
// id, plain name, file name, floor, lines of code
const FILES = [
  ["main", "App Entry", "main.tsx", 0, 10],
  ["app", "App Home", "App.tsx", 0, 733],
  ["html", "Page Shell", "index.html", 0, 14],
  ["css", "Visual Theme", "styles.css", 0, 900],
  ["intro", "Welcome Screen", "Intro.tsx", 1, 257],
  ["quiz", "Quiz Screen", "RehearsePanel.tsx", 1, 198],
  ["tour", "Guided Tour", "TourPanel.tsx", 1, 151],
  ["map", "Map Screen", "MapView.tsx", 1, 1670],
  ["chg", "Changes View", "ChangesPanel.tsx", 1, 175],
  ["dock", "Side Dock", "Dock.tsx", 2, 80],
  ["search", "Search Bar", "Search.tsx", 2, 140],
  ["coded", "Code Viewer", "Coded.tsx", 2, 6],
  ["panel", "Detail Sheet", "Panel.tsx", 2, 570],
  ["step", "Step Bar", "StepBar.tsx", 2, 68],
  ["icons", "Icon Set", "Icons.tsx", 2, 53],
  ["api", "Data Loader", "api.ts", 3, 376],
  ["words", "Copy Text", "words.ts", 3, 115],
  ["diff", "Diff Helper", "changes.ts", 3, 61],
  ["flight", "Camera Moves", "flight.ts", 3, 85],
  ["store", "Saved Settings", "storage.ts", 3, 20],
  ["late", "Slow Work Timer", "late.ts", 3, 19],
];

// Which file uses which. In the app these are the edges of the graph.
const USES = {
  main: ["app", "css"],
  app: ["intro", "quiz", "tour", "map", "chg", "search", "panel", "icons", "api", "words", "store", "late"],
  intro: ["dock", "icons", "api", "words", "store"],
  quiz: ["dock", "search", "coded", "icons", "api", "words"],
  tour: ["dock", "coded", "step", "icons", "api", "words"],
  map: ["panel", "flight", "icons", "api", "words", "store"],
  chg: ["dock", "coded", "diff", "icons", "api", "words"],
  panel: ["coded", "api", "words"],
  search: ["api", "words"],
  dock: ["icons"],
  step: ["api"],
  api: ["late", "diff"],
};
const STARTS = ["main", "html"];

// Steps from the start: walk outward from the start files, one "uses" link at a time.
// A file's number is the fewest links needed to reach it.
const steps = {};
for (const id of STARTS) steps[id] = 0;
for (let edge = STARTS.slice(); edge.length; ) {
  const next = [];
  for (const id of edge)
    for (const to of USES[id] || [])
      if (steps[to] === undefined) { steps[to] = steps[id] + 1; next.push(to); }
  edge = next;
}
const users = {};
for (const from in USES) for (const to of USES[from]) users[to] = (users[to] || 0) + 1;
const LANES = Math.max(...Object.values(steps)) + 1;

const D = 270, SLAB = 8;
const GAP = I.view === "floor" ? 300 : 165;
const th = (I.yaw * Math.PI) / 180, ph = (I.tilt * Math.PI) / 180;
const cT = Math.cos(th), sT = Math.sin(th), sP = Math.sin(ph), cP = Math.cos(ph);
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const build = clamp(I.build, 0, 1);
const focus = clamp(Math.round(I.focus), 0, 3);

// ---- layout: one band per step count; inside a band, blocks stand in columns ----
const LANE_PAD = 16, COL_GAP = 22, ROW_GAP = 20, EDGE = 22;
const blocks = {}, cells = [], laneW = new Array(LANES).fill(0);
for (let f = 0; f < 4; f++) {
  cells[f] = [];
  for (let l = 0; l < LANES; l++) {
    const list = FILES.filter((r) => r[3] === f && steps[r[0]] === l).map((r) => {
      const w = clamp(26 + Math.sqrt(r[4]) * 3.6, 44, 170), u = users[r[0]] || 0;
      return { id: r[0], plain: r[1], file: r[2], floor: f, loc: r[4], users: u, w, d: w * 0.72, h: 14 + u * 8 };
    }).sort((a, b) => b.loc - a.loc);
    const cols = [];
    let depth = 0;
    for (const b of list) {
      if (!cols.length || depth + ROW_GAP + b.d > D - 2 * EDGE) { cols.push([]); depth = b.d; } else depth += ROW_GAP + b.d;
      cols[cols.length - 1].push(b);
    }
    cells[f][l] = cols;
    laneW[l] = Math.max(laneW[l], cols.reduce((a, c) => a + Math.max(...c.map((b) => b.w)), 0) + Math.max(0, cols.length - 1) * COL_GAP);
  }
}
const laneX = [0];
for (let l = 0; l < LANES; l++) laneX.push(laneX[l] + laneW[l] + 2 * LANE_PAD);
const W = laneX[LANES];
for (let f = 0; f < 4; f++)
  for (let l = 0; l < LANES; l++) {
    const cols = cells[f][l], widths = cols.map((c) => Math.max(...c.map((b) => b.w)));
    let x = (laneX[l] + laneX[l + 1]) / 2 - (widths.reduce((a, b) => a + b, 0) + Math.max(0, cols.length - 1) * COL_GAP) / 2;
    cols.forEach((col, ci) => {
      col.sort((a, b) => a.h - b.h || b.loc - a.loc); // short blocks in front, so tall ones hide less
      let z = (D - (col.reduce((a, b) => a + b.d, 0) + (col.length - 1) * ROW_GAP)) / 2;
      for (const b of col) {
        b.x = x + (widths[ci] - b.w) / 2; b.z = z; z += b.d + ROW_GAP;
        blocks[b.id] = b;
      }
      x += widths[ci] + COL_GAP;
    });
  }
const baseY = (f) => (3 - f) * GAP;

// ---- projection ----
const raw = (x, y, z) => [x * cT - z * sT, -(x * sT + z * cT) * sP - y * cP];
const callouts = I.callouts && I.view !== "file" && I.view !== "flat";
const OPEN = I.view === "file" ? "quiz" : null;
const FNS = [["RehearsePanel", 62], ["ask", 24], ["pick", 18], ["Answer", 41], ["score", 12], ["next", 9]];
const OPEN_W = FNS.length * 24;
const bare = I.labels === false && !callouts; // a small picture without any text
const padL = callouts ? 168 : bare ? 14 : 28, padR = bare ? 14 : 28, padT = bare ? 14 : 50, padB = callouts ? 72 : bare ? 14 : 44;
const aw = pencil.width - padL - padR, ah = pencil.height - padT - padB;
let s, ox, oy;
if (I.view === "floor") {
  const pts = [[0, 0], [W, 0], [W, D], [0, D]].map(([x, z]) => raw(x, baseY(focus), z));
  const xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]);
  s = (aw * 0.94) / (Math.max(...xs) - Math.min(...xs));
  ox = padL + aw / 2 - ((Math.max(...xs) + Math.min(...xs)) / 2) * s;
  oy = padT + ah / 2 - ((Math.max(...ys) + Math.min(...ys)) / 2) * s + 10;
} else if (I.view === "file") {
  const b = blocks[OPEN], c = raw(b.x + b.w / 2, baseY(focus) + 30, b.z + b.d / 2);
  s = (aw * 0.62) / (OPEN_W * cT + b.d * sT);
  ox = padL + aw / 2 - c[0] * s;
  oy = padT + ah / 2 - c[1] * s + 30;
} else {
  const pts = [];
  for (let f = 0; f < 4; f++)
    for (const [x, z] of [[0, 0], [W, 0], [W, D], [0, D]]) {
      pts.push(raw(x, baseY(f) - SLAB, z), raw(x, baseY(f) + 70, z));
    }
  const xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]);
  s = Math.min(aw / (Math.max(...xs) - Math.min(...xs)), ah / (Math.max(...ys) - Math.min(...ys)));
  ox = padL + aw / 2 - ((Math.max(...xs) + Math.min(...xs)) / 2) * s;
  oy = padT + ah / 2 - ((Math.max(...ys) + Math.min(...ys)) / 2) * s;
}

// build-in animation state per floor (0 = bottom floor arrives first)
const floorT = (f) => clamp((build - (3 - f) * 0.14) / 0.3, 0, 1);
const riseT = (f) => clamp((build - 0.4 - (3 - f) * 0.06) / 0.3, 0, 1);
const dropOff = (f) => (1 - floorT(f)) * 70;
const P = (x, y, z, f) => {
  const r = raw(x, y, z);
  return [ox + r[0] * s, oy + r[1] * s - (f === undefined ? 0 : dropOff(f))];
};

const out = [];
const r1 = (n) => Math.round(n * 10) / 10;
const geo = (pts, close) => pts.map((p, i) => (i ? "L" : "M") + r1(p[0]) + " " + r1(p[1])).join(" ") + (close ? " Z" : "");
function path(name, geometry, pts, extra) {
  const xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]);
  const x = Math.min(...xs) - 1, y = Math.min(...ys) - 1;
  const w = Math.max(...xs) - x + 1, h = Math.max(...ys) - y + 1;
  const node = { type: "path", name, x, y, width: w, height: h, viewBox: [x, y, w, h], geometry, ...extra };
  out.push(node);
  return node;
}
const poly = (name, pts, fill, extra) => path(name, geo(pts, true), pts, { fill, ...extra });
const line = (name, pts, stroke, width, extra) =>
  path(name, geo(pts, false), pts, { fill: "#00000000", stroke, strokeWidth: width, strokeLinecap: "round", strokeLinejoin: "round", ...extra });
const grad = (pair) => ({ type: "gradient", gradientType: "linear", rotation: 180, colors: [{ color: pair[0], position: 0 }, { color: pair[1], position: 1 }] });
function glow(name, pts, color, strength) {
  const k = strength === undefined ? 1 : strength;
  line(name + " glow", pts, color + (k < 1 ? "12" : "1C"), 10);
  line(name + " halo", pts, color + (k < 1 ? "38" : "5C"), 4.5);
  line(name, pts, color + (k < 1 ? "B0" : "FF"), 1.7);
}

// ---- what is lit in each mode ----
const state = {}, links = [], flags = [];
const mode = I.mode;
if (mode === "selected") {
  state.quiz = "sel"; state.app = "in";
  for (const id of ["dock", "search", "coded", "api"]) state[id] = "out";
  links.push(["app", "quiz", C.incoming]);
  for (const id of ["dock", "search", "coded", "api"]) links.push(["quiz", id, C.accent]);
  flags.push(["quiz", "Quiz Screen", "sel"], ["app", "App Home"], ["api", "Data Loader"], ["dock", "Side Dock"], ["search", "Search Bar"], ["coded", "Code Viewer"]);
} else if (mode === "idle") {
  flags.push(["main", "App Entry", "", "starts the app"], ["map", "Map Screen", "", "1,670 lines"], ["api", "Data Loader", "", "used by 9 files"]);
} else if (mode === "story") {
  state.main = "route"; state.app = "route"; state.quiz = "sel";
  links.push(["main", "app", C.accent], ["app", "quiz", C.accent], ["quiz", "api", C.accent, 0.5]);
  flags.push(["quiz", "Quiz Screen", "sel"]);
} else if (mode === "quiz" || mode === "answered") {
  state.quiz = "sel";
  const done = mode === "answered";
  [["words", "A"], ["api", "B"], ["diff", "C"], ["store", "D"]].forEach(([id, letter]) => {
    state[id] = done ? (id === "api" ? "right" : "cand-off") : "cand";
    flags.push([id, letter, done ? (id === "api" ? "right" : "letter-off") : "letter", FILES.find((r) => r[0] === id)[1]]);
  });
  flags.push(["quiz", "Quiz Screen", "sel"]);
  if (done) links.push(["quiz", "api", C.good]);
} else if (mode === "changes") {
  state.quiz = "edited"; state.api = "edited"; state.late = "new";
  for (const id of ["app", "map", "tour", "chg", "intro"]) state[id] = "affected";
  flags.push(["quiz", "Quiz Screen"], ["api", "Data Loader"], ["late", "Slow Work Timer"]);
} else if (mode === "live") {
  // Changes while a file is being edited right now (by a person or a coding agent).
  state.quiz = "live"; state.api = "edited"; state.late = "new";
  for (const id of ["app", "map", "tour", "chg", "intro"]) state[id] = "affected";
  flags.push(["quiz", "Quiz Screen", "live", "being edited now"], ["api", "Data Loader"], ["late", "Slow Work Timer"]);
}
// Picture test: every block is named, and the selected file shows all of its real links.
if (I.test) {
  flags.length = 0; links.length = 0;
  for (const k in state) delete state[k];
  const plain = (id) => FILES.find((r) => r[0] === id)[1];
  if (mode === "selected") {
    state.quiz = "sel"; flags.push(["quiz", plain("quiz"), "sel"]);
    for (const from in USES) if (USES[from].includes("quiz")) { state[from] = "in"; links.push([from, "quiz", C.incoming]); flags.push([from, plain(from)]); }
    for (const to of USES.quiz) { state[to] = "out"; links.push(["quiz", to, C.accent]); flags.push([to, plain(to)]); }
  } else for (const r of FILES) flags.push([r[0], r[1]]);
}
if (I.view === "floor") {
  for (const r of FILES) if (r[3] === focus && !flags.find((f) => f[0] === r[0])) flags.push([r[0], r[1]]);
}

if (I.view === "file") { links.length = 0; flags.length = 0; }

// ---- Grid view (a proposal): the Stack seen from straight above. Rows = floors, columns = step bands. ----
if (I.view === "grid") {
  const headW = 126, x0 = 22 + headW, colW = (pencil.width - x0 - 22) / LANES, rowH = 34, pos = {};
  for (let l = 0; l < LANES; l++)
    out.push({ type: "text", name: "Steps " + l, x: x0 + l * colW + 12, y: 22, content: l === 0 ? "Start" : l + (l === 1 ? " step" : " steps"), fontFamily: "IBM Plex Sans", fontSize: 12.5, fontWeight: "500", fill: C.t2 });
  let y = 50;
  for (let f = 0; f < 4; f++) {
    const inCell = (l) => FILES.filter((r) => r[3] === f && steps[r[0]] === l).sort((a, b) => (users[b[0]] || 0) - (users[a[0]] || 0));
    const h = Math.max(1, ...[...Array(LANES).keys()].map((l) => inCell(l).length)) * rowH + 14;
    out.push({ type: "frame", name: FLOORS[f] + " row", x: x0, y, width: colW * LANES, height: h, cornerRadius: 10, fill: C.rowFill, stroke: C.rowStroke, strokeWidth: 1 });
    out.push({ type: "frame", name: FLOORS[f] + " tint", x: 22, y: y + 15, width: 9, height: 9, cornerRadius: 2.5, fill: FLOOR_HUE[f] });
    out.push({ type: "text", name: FLOORS[f], x: 38, y: y + 11, content: FLOORS[f], fontFamily: "IBM Plex Sans", fontSize: 12.5, fontWeight: "500", fill: C.t2 });
    for (let l = 0; l < LANES; l++) {
      if (l) line(FLOORS[f] + " band line " + l, [[x0 + l * colW, y + 1], [x0 + l * colW, y + h - 1]], C.rowStroke, 1);
      inCell(l).forEach((r, i) => {
        const st = state[r[0]], sel = st === "sel", cx = x0 + l * colW + 10, cy = y + 9 + i * rowH, w = colW - 20, u = users[r[0]] || 0;
        out.push({
          type: "frame", name: r[1] + " chip", x: cx, y: cy, width: w, height: rowH - 6, cornerRadius: 7, padding: [0, 10], justifyContent: "space_between", alignItems: "center",
          fill: sel ? C.accent + "26" : mix(LIGHT ? "#FFFFFF" : "#15161F", FLOOR_HUE[f], 0.1), stroke: sel ? C.accent : st === "in" ? C.incoming : st === "out" ? C.accent + "99" : C.rowStroke, strokeWidth: sel || st ? 1.5 : 1,
          children: [{ type: "text", name: r[1], content: r[1], fontFamily: "IBM Plex Sans", fontSize: 12.5, fontWeight: sel ? "600" : "500", fill: C.t1 }]
            .concat(u ? [{ type: "text", name: r[1] + " users", content: String(u), fontFamily: "IBM Plex Mono", fontSize: 11.5, fill: C.t3 }] : []),
        });
        pos[r[0]] = { x: cx, y: cy + (rowH - 6) / 2, r: cx + w };
      });
    }
    y += h + 12;
  }
  out.push({ type: "text", name: "Number note", x: x0 + 2, y: y + 2, content: "The number on a file = how many other files use it", fontFamily: "IBM Plex Sans", fontSize: 11.5, fill: C.t3 });
  links.forEach(([from, to, color], k) => {
    const a = pos[from], b = pos[to], gx = a.r + 4 + (k % 4) * 3;
    glow(from + " to " + to, b.x > a.r ? [[a.r, a.y], [gx, a.y], [gx, b.y], [b.x, b.y]] : [[a.r, a.y], [gx, a.y], [gx, b.y], [b.r, b.y]], color);
  });
  return out;
}

// ---- Flat view: the same floors seen from straight above, as four lists ----
if (I.view === "flat") {
  const gutter = 150, colW = (pencil.width - 28 - 76 - gutter) / 2, rowH = 36, pos = {};
  [[0, 2], [1, 3]].forEach((fl, ci) => {
    const x = 28 + ci * (colW + gutter);
    let y = 30;
    for (const f of fl) {
      out.push({ type: "text", name: FLOORS[f], x: x + 12, y, content: FLOORS[f], fontFamily: "IBM Plex Sans", fontSize: 12.5, fontWeight: "500", fill: C.t3 });
      y += 30;
      for (const r of FILES.filter((r) => r[3] === f).sort((a, b) => steps[a[0]] - steps[b[0]])) {
        const st = state[r[0]], sel = st === "sel";
        out.push({
          type: "frame", name: r[1] + " row", x, y, width: colW, height: rowH - 4, cornerRadius: 8, padding: [0, 12], justifyContent: "space_between", alignItems: "center",
          fill: sel ? C.accent + "26" : C.rowFill, stroke: sel ? C.accent : st === "in" ? C.incoming : st === "out" ? C.accent + "99" : C.rowStroke, strokeWidth: 1,
          children: [
            { type: "text", name: r[1], content: r[1], fontFamily: "IBM Plex Sans", fontSize: 13, fontWeight: sel ? "600" : "500", fill: C.t1 },
            { type: "text", name: r[2], content: r[2], fontFamily: "IBM Plex Mono", fontSize: 11.5, fill: C.t3 },
          ],
        });
        pos[r[0]] = { x, y: y + (rowH - 4) / 2, r: x + colW };
        y += rowH;
      }
      y += 40;
    }
  });
  let lane = 0;
  for (const [from, to, color] of links) {
    const a = pos[from], b = pos[to];
    if (a.x === b.x) {
      glow(from + " to " + to, [[a.r, a.y], [a.r + 26, a.y], [a.r + 26, b.y], [b.r, b.y]], color);
    } else {
      const ax = a.x < b.x ? a.r : a.x, bx = a.x < b.x ? b.x : b.r;
      const mid = Math.min(ax, bx) + 34 + lane * 22;
      lane++;
      glow(from + " to " + to, [[ax, a.y], [mid, a.y], [mid, b.y], [bx, b.y]], color);
    }
  }
  return out;
}

const center = (b) => [b.x + b.w / 2, b.z + b.d / 2];
const traces = [[], [], [], []], drops = [];
for (const [from, to, color, k] of build >= 1 ? links : []) {
  let a = blocks[from], b = blocks[to];
  if (b.floor < a.floor) [a, b] = [b, a];
  const [ax, az] = center(a), [bx, bz] = center(b);
  const fa = a.floor, y = baseY(fa) + 0.5;
  traces[fa].push({ name: from + " to " + to, pts: [P(ax, y, az, fa), P(bx, y, az, fa), P(bx, y, bz, fa)], color, k });
  if (b.floor !== fa) {
    drops.push({ name: from + " to " + to + " drop", pts: [P(bx, y, bz, fa), P(bx, baseY(b.floor) + b.h, bz, b.floor)], color, k, at: [bx, y, bz, fa], on: b });
  }
}

// ---- floors, bottom to top ----
for (let f = 3; f >= 0; f--) {
  const ft = floorT(f);
  if (ft <= 0) continue;
  if (I.view === "file" && f !== focus) continue;
  const Y = baseY(f);
  const dim = I.view === "floor" && f !== focus ? 0.42 : 1;
  const op = { opacity: ft * dim };
  const name = FLOORS[f];
  // The slab only covers the bands this floor has files in. A thin outline shows the full footprint,
  // so the same band lines up on every floor.
  const used = cells[f].map((c, l) => (c.length ? l : -1)).filter((l) => l >= 0);
  const X0 = laneX[used[0]], X1 = laneX[used[used.length - 1] + 1];
  const os = [], opnts = [];
  for (let l = 1; l < LANES; l++) { if (laneX[l] > X0 && laneX[l] < X1) continue; const a = P(laneX[l], Y, 0, f), b = P(laneX[l], Y, D, f); os.push(geo([a, b])); opnts.push(a, b); }
  const full = [P(0, Y, 0, f), P(W, Y, 0, f), P(W, Y, D, f), P(0, Y, D, f)];
  path(name + " footprint", geo(full, true) + " " + os.join(" "), full.concat(opnts), { fill: "#00000000", stroke: C.rest, strokeWidth: 1, ...op });
  poly(name + " slab left", [P(X0, Y, 0, f), P(X0, Y, D, f), P(X0, Y - SLAB, D, f), P(X0, Y - SLAB, 0, f)], C.slabLeft, op);
  poly(name + " slab front", [P(X0, Y, 0, f), P(X1, Y, 0, f), P(X1, Y - SLAB, 0, f), P(X0, Y - SLAB, 0, f)], C.slabFront, op);
  poly(name + " floor", [P(X0, Y, 0, f), P(X1, Y, 0, f), P(X1, Y, D, f), P(X0, Y, D, f)], C.slabTop, { stroke: C.slabStroke, strokeWidth: 1, ...op });
  for (const l of used) if (l % 2) poly(name + " band " + l, [P(laneX[l], Y, 0, f), P(laneX[l + 1], Y, 0, f), P(laneX[l + 1], Y, D, f), P(laneX[l], Y, D, f)], C.band, op);
  const gs = [], gp = [];
  for (let gz = 45; gz < D; gz += 45) { const a = P(X0, Y, gz, f), b = P(X1, Y, gz, f); gs.push(geo([a, b])); gp.push(a, b); }
  path(name + " grid", gs.join(" "), gp, { fill: "#00000000", stroke: C.grid, strokeWidth: 1, ...op });
  const ls = [], lp = [];
  for (let l = 1; l < LANES; l++) { if (laneX[l] <= X0 || laneX[l] >= X1) continue; const a = P(laneX[l], Y, 0, f), b = P(laneX[l], Y, D, f); ls.push(geo([a, b])); lp.push(a, b); }
  if (ls.length) path(name + " step bands", ls.join(" "), lp, { fill: "#00000000", stroke: C.lane, strokeWidth: 1, ...op });
  line(name + " front edge", [P(X0, Y, D, f), P(X0, Y, 0, f), P(X1, Y, 0, f)], C.slabHi, 1.2, op);

  for (const t of traces[f]) glow(t.name, t.pts, t.color, t.k);

  const here = Object.values(blocks).filter((b) => b.floor === f);
  here.sort((a, b) => b.x * sT + b.z * cT - (a.x * sT + a.z * cT));
  for (const b of here) {
    const st = state[b.id];
    const h = Math.max(1, b.h * riseT(f));
    const x0 = b.x, x1 = b.x + b.w, z0 = b.z, z1 = b.z + b.d, y0 = Y, y1 = Y + h;
    const sel = st === "sel";
    if (b.id === OPEN) {
      // an opened file: one upright pane per function, tall = long function
      const fns = FNS, ox0 = b.x + b.w / 2 - OPEN_W / 2, ox1 = ox0 + OPEN_W;
      poly(b.plain + " footprint", [P(ox0, Y, z0, f), P(ox1, Y, z0, f), P(ox1, Y, z1, f), P(ox0, Y, z1, f)], C.accent + "14", { stroke: C.accent, strokeWidth: 1.2 });
      const step = OPEN_W / fns.length;
      for (let i = fns.length - 1; i >= 0; i--) {
        const [fn, lines] = fns[i], on = i === 1;
        const px = ox0 + step * (i + 0.5), tall = 14 + lines * 0.75, up = on ? 14 : 0;
        const q = [P(px, Y + up, z0, f), P(px, Y + up, z1, f), P(px, Y + up + tall, z1, f), P(px, Y + up + tall, z0, f)];
        poly(fn + " pane", q, on ? C.accent + "3D" : C.pane, { stroke: on ? C.accent : C.paneStroke, strokeWidth: on ? 1.6 : 1, strokeLinejoin: "round" });
        const segs = [], pts = [], rows = Math.max(2, Math.round(lines / 4));
        for (let r = 0; r < rows; r++) {
          const yy = Y + up + tall - 5 - r * ((tall - 9) / rows), len = (0.3 + 0.62 * Math.random()) * (b.d - 9);
          const ind = r === 0 ? 0 : 4, a = P(px, yy, z1 - 4 - ind, f), c = P(px, yy, z1 - 4 - ind - len, f);
          segs.push(geo([a, c])); pts.push(a, c);
        }
        path(fn + " code lines", segs.join(" "), pts, { fill: "#00000000", stroke: on ? C.t1 + "B0" : C.t3 + "80", strokeWidth: 1.4, strokeLinecap: "round" });
        if (on) {
          const p = P(px, Y + up + tall, z0, f);
          line(fn + " stem", [[p[0], p[1]], [p[0], p[1] - 22]], C.accent, 1);
          out.push({ type: "frame", name: fn + " label", x: p[0], y: p[1] - 45, height: 23, padding: [0, 8], alignItems: "center", cornerRadius: 6, fill: C.chip, stroke: C.accent, strokeWidth: 1,
            children: [{ type: "text", name: fn, content: fn + "()", fontFamily: "IBM Plex Mono", fontSize: 12, fontWeight: "600", fill: C.t1 }] });
        }
      }
      continue;
    }
    const bo = { opacity: ft * dim * (st === "cand-off" ? 0.55 : 1) * (OPEN ? 0.16 : 1) };
    poly(b.plain + " left", [P(x0, y0, z0, f), P(x0, y0, z1, f), P(x0, y1, z1, f), P(x0, y1, z0, f)], grad(sel ? C.selLeft : C.left), bo);
    poly(b.plain + " front", [P(x0, y0, z0, f), P(x1, y0, z0, f), P(x1, y1, z0, f), P(x0, y1, z0, f)], grad(sel ? C.selFront : C.front), bo);
    let stroke = C.edge, sw = 1, top = sel ? C.selTop : FLOOR_TOP[b.floor];
    if (sel) { stroke = C.accent; sw = 1.6; }
    if (st === "in") { stroke = C.incoming; sw = 1.6; }
    if (st === "out" || st === "route") { stroke = C.accent; sw = 1.6; }
    if (st === "cand") { stroke = C.t1; sw = 1.4; }
    if (st === "right") { stroke = C.good; sw = 1.8; top = LIGHT ? "#CDEBD6" : "#2B4A35"; }
    if (st === "edited") { stroke = C.incoming; sw = 1.8; }
    if (st === "live") { stroke = C.incoming; sw = 2.2; top = LIGHT ? "#F6E3BC" : "#4A3D22"; }
    if (st === "new") { stroke = C.good; sw = 1.8; top = LIGHT ? "#CDEBD6" : "#2B4A35"; }
    const tp = [P(x0, y1, z0, f), P(x1, y1, z0, f), P(x1, y1, z1, f), P(x0, y1, z1, f)];
    poly(b.plain + " top", tp, top, { stroke, strokeWidth: sw, strokeLinejoin: "round", ...bo });
    if (st === "edited") {
      const segs = [], pts = [];
      for (let c = 9; c < b.w + b.d; c += 9) {
        const u1 = Math.max(0, c - b.d), u2 = Math.min(b.w, c);
        const p = P(x0 + u1, y1, z0 + c - u1, f), q = P(x0 + u2, y1, z0 + c - u2, f);
        segs.push("M" + r1(p[0]) + " " + r1(p[1]) + " L" + r1(q[0]) + " " + r1(q[1]));
        pts.push(p, q);
      }
      path(b.plain + " edited stripes", segs.join(" "), pts, { fill: "#00000000", stroke: C.incoming + "B8", strokeWidth: 1.2 });
    }
    if (st === "new") {
      const [cx, cz] = center(b), r = Math.min(b.w, b.d) * 0.26;
      const a = [P(cx - r, y1, cz, f), P(cx + r, y1, cz, f)], v = [P(cx, y1, cz - r, f), P(cx, y1, cz + r, f)];
      path(b.plain + " new mark", geo(a) + " " + geo(v), [...a, ...v], { fill: "#00000000", stroke: C.good, strokeWidth: 1.8, strokeLinecap: "round" });
    }
    if (st === "live") {
      // a filled dot inside a ring: in the app the ring pulses while the file is being edited
      const [cx, cz] = center(b), r = Math.min(b.w, b.d) * 0.3, ring = [], dot = [];
      for (let i = 0; i < 20; i++) {
        const a = (i / 20) * 6.2832;
        ring.push(P(cx + Math.cos(a) * r, y1, cz + Math.sin(a) * r, f));
        dot.push(P(cx + Math.cos(a) * r * 0.42, y1, cz + Math.sin(a) * r * 0.42, f));
      }
      poly(b.plain + " being edited ring", ring, "#00000000", { stroke: C.incoming, strokeWidth: 1.5 });
      poly(b.plain + " being edited dot", dot, C.incoming, {});
    }
    if (st === "affected") {
      const [cx, cz] = center(b), r = Math.min(b.w, b.d) * 0.3, ring = [];
      for (let i = 0; i < 20; i++) ring.push(P(cx + Math.cos((i / 20) * 6.2832) * r, y1, cz + Math.sin((i / 20) * 6.2832) * r, f));
      poly(b.plain + " might be affected", ring, "#00000000", { stroke: C.t2, strokeWidth: 1.3 });
    }
  }
  for (const d of drops) {
    if (d.at[3] !== f) continue;
    const [x, y, z] = d.at, r = 5;
    poly(d.name + " through floor", [P(x - r, y, z, f), P(x, y, z - r, f), P(x + r, y, z, f), P(x, y, z + r, f)], d.color + "40", { stroke: d.color, strokeWidth: 1 });
  }
}

// ---- beams that drop between floors ----
for (const d of drops) {
  glow(d.name, d.pts, d.color, d.k);
  const b = d.on, [cx, cz] = center(b), y = baseY(b.floor) + b.h, r = 6;
  poly(d.name + " landing", [P(cx - r, y, cz, b.floor), P(cx, y, cz - r, b.floor), P(cx + r, y, cz, b.floor), P(cx, y, cz + r, b.floor)], d.color, {});
}
if (mode === "story" && build >= 1) {
  const q = blocks.quiz, [cx, cz] = center(q), p = P(cx, baseY(1) + q.h, cz, 1);
  out.push({ type: "ellipse", name: "Story pulse glow", x: p[0] - 13, y: p[1] - 13, width: 26, height: 26, fill: C.accent + "33" });
  out.push({ type: "ellipse", name: "Story pulse", x: p[0] - 4.5, y: p[1] - 4.5, width: 9, height: 9, fill: LIGHT ? C.accent : "#FFFFFF" });
}

// ---- band lines run down the front of the building, so a band reads the same on every floor ----
if (callouts && build >= 1 && I.view === "building") {
  for (let l = 0; l <= LANES; l++) line("Band line " + l, [P(laneX[l], baseY(0), 0, 0), P(laneX[l], baseY(3) - SLAB, 0, 3)], C.lane, 1);
}

// ---- upright labels on stems; a label that would cover another one gets a longer stem ----
const placed = [];
const hit = (a, b) => a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
const anchor = (id) => { const b = blocks[id], [cx, cz] = center(b); return P(cx, baseY(b.floor) + b.h, cz, b.floor); };
const shown = (build >= 1 && I.labels !== false ? flags : []).filter(([id]) => !(I.view === "floor" && blocks[id].floor !== focus && !state[id]));
shown.sort((a, b) => (b[2] === "sel") - (a[2] === "sel") || anchor(b[0])[1] - anchor(a[0])[1]);
for (const [id, label, kind, note] of shown) {
  const p = anchor(id);
  const letter = (kind && kind.startsWith("letter")) || kind === "right";
  const wide = label.length * 6.9 + 16 + (note ? note.length * 6.5 + 7 : 0);
  let lift = 20, box;
  for (;;) {
    box = [p[0] - 4, p[1] - lift - 27, wide + 8, 31];
    if (lift > 150 || !placed.some((r) => hit(r, box))) break;
    lift += 9;
  }
  placed.push(box);
  let fill = C.chip, stroke = C.chipStroke, text = C.t1;
  if (kind === "sel") { stroke = C.accent; }
  if (kind === "live") { stroke = C.incoming; }
  if (kind === "right") { fill = C.good; stroke = C.good; text = LIGHT ? "#FFFFFF" : "#0C0D12"; }
  if (kind === "letter-off") { text = C.t3; }
  line(label + " stem", [[p[0], p[1]], [p[0], p[1] - lift]], kind === "right" ? C.good : stroke, 1);
  out.push({ type: "ellipse", name: label + " anchor", x: p[0] - 2.5, y: p[1] - 2.5, width: 5, height: 5, fill: kind === "right" ? C.good : kind === "sel" || kind === "live" ? stroke : C.t1 });
  out.push({
    type: "frame", name: label + " label", x: p[0], y: p[1] - lift - 23, height: 23,
    padding: letter ? [0, 7] : [0, 8], gap: 7, alignItems: "center", justifyContent: "center", cornerRadius: 6, fill, stroke, strokeWidth: 1,
    children: [{ type: "text", name: label, content: label, fontFamily: letter ? "IBM Plex Mono" : "IBM Plex Sans", fontSize: 12, fontWeight: letter || kind === "sel" || note ? "600" : "500", fill: text }]
      .concat(note ? [{ type: "text", name: label + " note", content: note, fontFamily: "IBM Plex Sans", fontSize: 12, fontWeight: letter ? "500" : "normal", fill: letter ? (kind === "letter-off" ? C.t3 : text) : C.t3 }] : []),
  });
}

// ---- steps from the start, written once under the front edge of the lowest floor ----
if (callouts && build >= 1) {
  const f = I.view === "floor" ? focus : 3, Y = baseY(f) - SLAB;
  for (let l = 0; l < LANES; l++) {
    const p = P((laneX[l] + laneX[l + 1]) / 2, Y, 0, f);
    out.push({ type: "text", name: "Steps " + l, x: p[0] - 45, y: p[1] + 16, textGrowth: "fixed-width", width: 90, textAlign: "center", content: l === 0 ? "Start" : l + (l === 1 ? " step" : " steps"), fontFamily: "IBM Plex Sans", fontSize: 12, fontWeight: "500", fill: C.t2 });
    if (l) { const a = P(laneX[l], Y, 0, f); line("Steps tick " + l, [a, [a[0], a[1] + 8]], C.lane, 1); }
  }
}

// ---- floor names with leader lines (this is also the floor switcher) ----
if (callouts && build >= 1) {
  const cx = Math.max(16, Math.min(...[0, 1, 2, 3].map((f) => P(0, baseY(f), D, f)[0])) - 276);
  for (let f = 0; f < 4; f++) {
    const c = P(0, baseY(f), D, f);
    if (c[1] < 20 || c[1] > pencil.height - 20) continue;
    const on = I.view === "floor" && f === focus;
    out.push({ type: "text", name: FLOORS[f], x: cx, y: c[1] - 9, textGrowth: "fixed-width", width: 118, textAlign: "right", content: FLOORS[f], fontFamily: "IBM Plex Sans", fontSize: 12.5, fontWeight: on ? "600" : "500", fill: on ? C.t1 : C.t2 });
    line(FLOORS[f] + " leader", [[cx + 126, c[1]], [c[0] - 6, c[1]]], on ? C.accent : C.rest, 1);
    out.push({ type: "frame", name: FLOORS[f] + " tint", x: c[0] - 11, y: c[1] - 4.5, width: 9, height: 9, cornerRadius: 2.5, fill: FLOOR_HUE[f] });
  }
}

return out;
