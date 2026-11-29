// The map: boxes for the things in one view, arrows for what uses what.
//
// The boxes are ordinary HTML buttons (so text stays sharp and the keyboard
// works) placed inside one "world" element. Moving and zooming the map only
// changes that element's CSS transform. The arrows are one SVG drawing in
// the same world.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Trace, View, ViewEdge, ViewNode } from "./api";
import { markWords, type Mark } from "./changes";
import { easeInOut, pathThrough, zoomPath } from "./flight";
import { count, holdsFiles, linkSentence } from "./words";

/** Height of one box in pixels (before zooming). */
const BOX_H = 34;
/** Height of a box in a view where boxes have a description, which shows
    on a second line when the map is zoomed in. */
const TALL_BOX_H = 46;
/** From this zoom on, the description of each box can be read. */
const DETAIL_ZOOM = 1;
/** One width for all boxes of a view, fitted to its longest name. */
const MIN_BOX_W = 140;
const MAX_BOX_W = 240;
/** The server places boxes in box widths (x) and rows (y). A row is a box
    and the free space under it, where the lines bend. */
const ROW = BOX_H + 66;
/** Length of the tip at the end of a line. */
const TIP = 9;
/** Free space kept beside a line that passes outside the outermost boxes. */
const LANE_ROOM = 12;
/** A line that passes a row of boxes runs straight until it is this far
    above and below them, and bends only in the free space between rows. */
const CLEAR = 8;
const MIN_ZOOM = 0.15;
/** The smallest zoom at which the names on the boxes can still be read:
    their 13 px letters are 11 px on the screen. */
const READABLE_ZOOM = 0.85;
/** A view that fits the window at this zoom or more is shown whole when
    it opens: its names are 10 px or more, and no box is cut off. */
const WHOLE_ZOOM = 0.75;
/** Empty space kept around the picture when it is fitted to the window. */
const MARGIN = 40;
const MAX_ZOOM = 3;
/** How long the map takes to move to a new place by itself, in milliseconds. */
const GLIDE_MS = 160;
/** Zooming changes the level, like stepping closer to a thing or away
    from it. From `OPEN_FROM` on, what is inside the box under the pointer
    fades in over that box and grows with the zoom. At `OPEN_AT` only the
    inside is left, shown whole, and it becomes the view. Zooming out runs
    the same picture backward. */
const OPEN_FROM = 1.5;
const OPEN_AT = MAX_ZOOM;
/** How long the map takes when it finishes such a move by itself. */
const PASSAGE_MS = 300;
/** A turn of the wheel is spread over a few frames, so a mouse wheel
    zooms as evenly as a trackpad. */
const WHEEL_EASE_MS = 45;
/** The most one wheel event may move, in pixels: one click of a mouse
    wheel zooms by about 9 percent. */
const WHEEL_STEP_MAX = 50;
/** After this long without a wheel event, the turn is over. */
const WHEEL_REST_MS = 140;
/** During the tour the map goes to each stop by itself. In a big view it
    shows the stop's box at this zoom, where the name is easy to read. */
const STOP_ZOOM = 0.9;
/** How long the two views in a tour fade are shown together. */
const TOUR_FADE_MS = 350;
/** The map's trips to the tour's stops take at least the first and at most
    the second. A longer way takes longer. */
const TRIP_MIN_MS = 450;
const TRIP_MAX_MS = 1300;
/** How much farther out the top view is shown than its usual fit. */
const TRIP_OVER = 1.3;
/** How long the stop's box is marked once the map is there. */
const LANDED_MS = 900;

interface Point {
  x: number;
  y: number;
}

/** Where the map is: zoom `k` and offset `x`, `y` in screen pixels. */
interface Camera {
  k: number;
  x: number;
  y: number;
}

interface Props {
  view: View;
  selected: string | null;
  /** The way from the start of the program to the selected thing. */
  trace: Trace | null;
  /** Set while changes are shown: the boxes that hold changed code. */
  marks: Map<string, Mark> | null;
  /** Also draw the lines that a path of other lines already explains. */
  allLinks: boolean;
  onSelect: (id: string | null) => void;
  /** Show another view. `loaded` is that view, when the map has it already. */
  onOpen: (viewId: string, loaded?: View) => void;
  /** Show another view with one of its boxes selected. */
  onVisit: (viewId: string, selected: string) => void;
  /** Get a view that is not shown yet: the one inside a box, or the one around this view. */
  load: (viewId: string) => Promise<View | null>;
  /** The view that holds this one, if any. Zooming far out goes there. */
  parent: string | null;
  /** A view already fetched, for trips through the map. */
  known: (viewId: string) => View | undefined;
  /** Set while the tour is at one of its stops: the number of that stop.
      The map then moves to the selected box by itself, or shows the whole
      view when nothing is selected. */
  guide: number | null;
  /** Filled in by the map, so the status bar's buttons can move it. */
  tools: { current: MapTools | null };
}

/** What the zoom buttons in the status bar can ask of the map. */
export interface MapTools {
  /** Zoom in (a number above 1) or out (below 1) around the middle. */
  zoom: (factor: number) => void;
  /** Show every box. */
  fit: () => void;
}

function clamp(value: number, low: number, high: number): number {
  return Math.min(high, Math.max(low, value));
}

/** The first sentence of a description, as plain words. */
function firstSentence(text: string | null): string {
  if (!text) return "";
  const plain = text.replace(/`/g, "").replace(/\s+/g, " ").trim();
  const end = plain.search(/[.!?](\s|$)/);
  return end < 0 ? plain : plain.slice(0, end + 1);
}

/** What a box says: its name, one small fact that differs per box, and
    the first sentence of what it is, shown when zoomed in. */
function boxText(node: ViewNode): { name: string; fact: string; about: string } {
  const about = firstSentence(node.description);
  // A group's name says how many files it holds: "transcript.rs + 6".
  if (node.kind === "group") return { name: node.label, fact: "", about };
  if (holdsFiles(node.kind)) return { name: node.label, fact: count(node.weight, "file"), about };
  // The same number as the panel's "Used by" list. Where the program
  // starts, nothing uses the file, so that place says so instead.
  const fact = node.starts ? "starts here" : node.users > 0 ? `used by ${node.users}` : "";
  // The name says what kind of thing it is: `name()` is a function.
  if (node.kind === "function") return { name: `${node.label}()`, fact, about };
  // A file's label can be a whole path. The box shows the name; the
  // whole path is in its tooltip and in the panel.
  return { name: node.label.slice(node.label.lastIndexOf("/") + 1), fact, about };
}

/** A description this short is a few words, like "Checks the server.",
    and the box is made wide enough to show it whole. A longer one is a
    sentence, and is cut off where the box ends. */
const SHORT_ABOUT = 34;

/** The width that fits the longest text of a view's boxes. */
function boxWidth(texts: Iterable<{ name: string; fact: string; about: string }>): number {
  let widest = 0;
  for (const { name, fact, about } of texts) {
    // About 7.3 pixels per letter of a name and 6.3 per letter of a fact.
    widest = Math.max(widest, name.length * 7.3 + (fact ? fact.length * 6.3 + 10 : 0));
    // About 6.2 pixels per letter of a description. It has 23 pixels of
    // padding and border, and no marker beside it.
    if (about.length <= SHORT_ABOUT) widest = Math.max(widest, about.length * 6.2 + 23 - 38);
  }
  // 38 pixels for the padding and the marker of a box that opens.
  return clamp(Math.ceil(widest + 38), MIN_BOX_W, MAX_BOX_W);
}

/** One line of the map, ready to draw. */
interface Wire {
  edge: ViewEdge;
  key: string;
  d: string;
  /** The tip at the box that is used and, for a two-way line, one at the
      other box too. `at` is the box the tip points at. */
  tips: { d: string; at: string }[];
  /** Where the words about this line are written. */
  mid: Point;
  /** How thick the line is while it is looked at: thicker for more links. */
  width: number;
  /** How thick it is the rest of the time: thin, so many lines stay calm. */
  quietWidth: number;
}

/** A smooth piece of line between two points, vertical at both ends. */
function bend(from: Point, to: Point): string {
  if (Math.abs(from.x - to.x) < 0.5) return `L${to.x},${to.y}`;
  const middle = (from.y + to.y) / 2;
  return `C${from.x},${middle} ${to.x},${middle} ${to.x},${to.y}`;
}

/** A triangle with its point at (x, y), opening against `direction`. */
function tipShape(x: number, y: number, direction: number, length: number): string {
  const wide = length * 0.46;
  const base = y - direction * length;
  return `M${x - wide},${base} L${x + wide},${base} L${x},${y} z`;
}

/**
 * Work out the curve of every line. The server gives each line the points
 * it passes between its two boxes, in lanes that are free of boxes. Here
 * the lines of one box are spread along its top and bottom edge, in the
 * order of where they go, so they do not leave from one spot and cross.
 */
function wire(edges: ViewEdge[], at: Map<string, Point>, boxW: number, boxH: number): Wire[] {
  interface End {
    box: Point;
    /** The point the line goes to next from this box. */
    next: Point;
    slot: string;
    offset: number;
  }
  const half = boxH / 2;
  const drafts = [];
  const slots = new Map<string, End[]>();
  for (const edge of edges) {
    const from = at.get(edge.src);
    const to = at.get(edge.dst);
    if (!from || !to || edge.src === edge.dst) continue;
    const points = edge.points.map(([x, y]) => ({ x: x * boxW, y: y * ROW }));
    // 1 when the line runs down the screen, -1 when it runs up.
    const direction = to.y >= from.y ? 1 : -1;
    const start: End = { box: from, next: points[0] ?? to, slot: `${edge.src}|${direction}`, offset: 0 };
    const end: End = { box: to, next: points[points.length - 1] ?? from, slot: `${edge.dst}|${-direction}`, offset: 0 };
    for (const one of [start, end]) {
      const list = slots.get(one.slot);
      if (list) list.push(one);
      else slots.set(one.slot, [one]);
    }
    drafts.push({ edge, from, to, points, direction, start, end });
  }

  // Spread the line ends evenly along each edge of each box: one end in
  // the middle, two at one third and two thirds, and so on.
  for (const ends of slots.values()) {
    // Lines that go to the same next point share one place on the edge.
    const places = new Map<string, { next: Point; offset: number }>();
    for (const one of ends) places.set(`${one.next.x},${one.next.y}`, { next: one.next, offset: 0 });
    const sorted = [...places.values()].sort((a, b) => a.next.x - b.next.x || a.next.y - b.next.y);
    sorted.forEach((place, index) => {
      place.offset = ((index + 1) / (sorted.length + 1) - 0.5) * boxW;
    });
    for (const one of ends) one.offset = places.get(`${one.next.x},${one.next.y}`)!.offset;
  }

  return drafts.map(({ edge, from, to, points, direction, start, end }) => {
    const twoWay = edge.back_count > 0;
    const first = { x: from.x + start.offset, y: from.y + direction * (half + (twoWay ? TIP : 0)) };
    const last = { x: to.x + end.offset, y: to.y - direction * (half + TIP) };
    let d = `M${first.x},${first.y}`;
    let now = first;
    for (const point of points) {
      const before = { x: point.x, y: point.y - direction * (half + CLEAR) };
      const after = { x: point.x, y: point.y + direction * (half + CLEAR) };
      d += bend(now, before) + `L${after.x},${after.y}`;
      now = after;
    }
    d += bend(now, last);
    const tips = [{ d: tipShape(last.x, to.y - direction * half, direction, TIP), at: edge.dst }];
    if (twoWay) tips.push({ d: tipShape(first.x, from.y + direction * half, -direction, TIP), at: edge.src });
    const middle = points[Math.floor(points.length / 2)];
    return {
      edge,
      key: `${edge.src}>${edge.dst}`,
      d,
      tips,
      mid: middle ?? { x: (first.x + last.x) / 2, y: (first.y + last.y) / 2 },
      width: 1.2 + Math.min(4, Math.log2(edge.count + edge.back_count)) * 0.5,
      quietWidth: 1 + Math.min(2, Math.log2(edge.count + edge.back_count)) * 0.2,
    };
  });
}

/** Pixel position of every box of a view, the rectangle around all of
    them, and its lines. */
function place(view: View) {
  const texts = new Map(view.nodes.map((node) => [node.id, boxText(node)]));
  // Boxes with the same name, like seven README.md, add their folder:
  // "README.md · backend/".
  const named = new Map<string, ViewNode[]>();
  for (const node of view.nodes) {
    if (node.kind !== "file" && node.kind !== "document") continue;
    const name = texts.get(node.id)!.name;
    named.set(name, [...(named.get(name) ?? []), node]);
  }
  for (const [name, same] of named) {
    if (same.length < 2) continue;
    const folderOf = (node: ViewNode, whole: boolean) => {
      const dir = node.id.slice(0, node.id.lastIndexOf("/") + 1);
      if (whole || !dir) return dir || "top folder";
      return dir.slice(dir.lastIndexOf("/", dir.length - 2) + 1);
    };
    // The last folder is enough unless two share it too.
    const last = same.map((node) => folderOf(node, false));
    const whole = new Set(last).size < last.length;
    for (const node of same) texts.get(node.id)!.name = `${name} · ${folderOf(node, whole)}`;
  }
  const boxW = boxWidth(texts.values());
  const boxH = [...texts.values()].some((text) => text.about) ? TALL_BOX_H : BOX_H;
  const at = new Map<string, Point>();
  let left = Infinity;
  let right = -Infinity;
  let top = Infinity;
  let bottom = -Infinity;
  for (const node of view.nodes) {
    const point = { x: node.x * boxW, y: node.y * ROW };
    at.set(node.id, point);
    left = Math.min(left, point.x - boxW / 2);
    right = Math.max(right, point.x + boxW / 2);
    top = Math.min(top, point.y);
    bottom = Math.max(bottom, point.y);
  }
  // A line can pass outside the outermost boxes.
  for (const edge of view.edges) {
    for (const [x] of edge.points) {
      left = Math.min(left, x * boxW - LANE_ROOM);
      right = Math.max(right, x * boxW + LANE_ROOM);
    }
  }
  const bounds = { x: left, y: top - boxH / 2, w: right - left, h: bottom - top + boxH };
  // Keyboard order: left to right, top to bottom.
  const ordered = [...view.nodes].sort((a, b) => a.y - b.y || a.x - b.x);
  // A box that many others use stands out before any line is read.
  const most = Math.max(0, ...view.nodes.map((node) => node.used_by));
  const hubs = new Set(view.nodes.filter((node) => node.used_by >= 3 && node.used_by >= most * 0.6).map((node) => node.id));
  // Places outside the view, in rows above and below it. They are left out
  // of `bounds`, so zooming between views lines up the views' own boxes,
  // and their lines are worked out apart so they do not move the others.
  const outside = view.outside ?? [];
  for (const node of outside) {
    texts.set(node.id, outsideText(node));
    at.set(node.id, { x: node.x * boxW, y: node.y * ROW });
  }
  const wires = wire(view.edges, at, boxW, boxH);
  const outerWires = wire(view.outside_edges ?? [], at, boxW, boxH);
  // With those places too, for the Fit button: nothing is cut off.
  let all = bounds;
  if (outside.length > 0) {
    const xs = outside.map((node) => node.x * boxW);
    const ys = outside.map((node) => node.y * ROW);
    const x = Math.min(bounds.x, ...xs.map((x) => x - boxW / 2));
    const y = Math.min(bounds.y, ...ys.map((y) => y - boxH / 2));
    const r = Math.max(bounds.x + bounds.w, ...xs.map((x) => x + boxW / 2));
    const b = Math.max(bounds.y + bounds.h, ...ys.map((y) => y + boxH / 2));
    all = { x, y, w: r - x, h: b - y };
  }
  return { at, bounds, all, ordered, outside, boxW, boxH, texts, hubs, wires, outerWires };
}

/** What the box of a place outside the view says: the name of the box it
    is where it is drawn. */
function outsideText(node: ViewNode): { name: string; fact: string; about: string } {
  const file = node.subkind === "file" || node.subkind === "document" || node.subkind === "config";
  const name = file ? node.label.slice(node.label.lastIndexOf("/") + 1) : node.subkind === "function" ? `${node.label}()` : node.label;
  return { name, fact: "", about: firstSentence(node.description) };
}

type Placed = ReturnType<typeof place>;

const pictures = new WeakMap<View, Placed>();

/** The picture of a view. It is worked out once per view. */
function placedFor(view: View): Placed {
  let placed = pictures.get(view);
  if (!placed) {
    placed = place(view);
    pictures.set(view, placed);
  }
  return placed;
}

/** A view next to the one that is shown: the view around it, or the view
    inside one of its boxes. `door` is the box that leads from the outer of
    the two views into the inner one. */
interface Neighbor {
  view: View;
  placed: Placed;
  door: string;
}

/** The zoom and place at which every box is visible, however small that
    makes them. With `all`, the places outside the view too. */
function fitOf(placed: Placed, element: HTMLElement, all = false): Camera | null {
  const bounds = all ? placed.all : placed.bounds;
  if (!(bounds.w > 0)) return null;
  const k = clamp(
    Math.min((element.clientWidth - MARGIN * 2) / bounds.w, (element.clientHeight - MARGIN * 2) / bounds.h),
    MIN_ZOOM,
    1.1,
  );
  return {
    k,
    x: (element.clientWidth - bounds.w * k) / 2 - bounds.x * k,
    y: (element.clientHeight - bounds.h * k) / 2 - bounds.y * k,
  };
}

// An outer view and the view inside one of its boxes are two pictures of
// one place. Their cameras are tied together: the inner view sits on the
// middle of its box, and it is shown whole when the outer view is zoomed
// to `OPEN_AT`. So for every camera of one there is a camera of the other,
// and the map can change from one to the other without a jump.

/** How much smaller the inner view is drawn than the outer one. */
function innerScale(inner: Placed, element: HTMLElement): number {
  return (fitOf(inner, element)?.k ?? 1) / OPEN_AT;
}

function middleOf(placed: Placed): Point {
  const { bounds } = placed;
  return { x: bounds.x + bounds.w / 2, y: bounds.y + bounds.h / 2 };
}

/** The camera of the inner view that goes with a camera of the outer one. */
function innerCamera(outer: Camera, door: Point, inner: Placed, element: HTMLElement): Camera {
  const k = outer.k * innerScale(inner, element);
  const middle = middleOf(inner);
  return { k, x: door.x * outer.k + outer.x - middle.x * k, y: door.y * outer.k + outer.y - middle.y * k };
}

/** The camera of the outer view that goes with a camera of the inner one. */
function outerCamera(now: Camera, door: Point, inner: Placed, element: HTMLElement): Camera {
  const k = now.k / innerScale(inner, element);
  const middle = middleOf(inner);
  return { k, x: middle.x * now.k + now.x - door.x * k, y: middle.y * now.k + now.y - door.y * k };
}

/** How far the change from the outer view (0) to the inner view (1) is,
    at this zoom of the outer view. */
function progress(outerZoom: number): number {
  return clamp((outerZoom - OPEN_FROM) / (OPEN_AT - OPEN_FROM), 0, 1);
}

/** 0 below `low`, 1 above `high`, and a smooth step between. */
function ramp(low: number, high: number, value: number): number {
  const part = clamp((value - low) / (high - low), 0, 1);
  return part * part * (3 - 2 * part);
}

// The outer view is gone before the inner one is fully there, so the two
// are never both at full strength.
const outerOpacity = (part: number) => 1 - ramp(0.15, 0.6, part);
const innerOpacity = (part: number) => ramp(0.25, 0.75, part);

/** The camera after zooming by `factor` around the screen point (px, py). */
function around(from: Camera, px: number, py: number, factor: number): Camera {
  return { k: from.k * factor, x: px - (px - from.x) * factor, y: py - (py - from.y) * factor };
}

function transformOf({ k, x, y }: Camera): string {
  return `translate(${x}px, ${y}px) scale(${k})`;
}

/** Close enough to read the descriptions under the names: the boxes show
    them. The class only changes when the zoom crosses the line. */
function closeUp(element: HTMLElement, k: number) {
  const close = k >= DETAIL_ZOOM;
  if (element.classList.contains("is-close") !== close) element.classList.toggle("is-close", close);
}

/** Place a neighbor's picture and set how strongly it shows. */
function show(element: HTMLElement, at: Camera, opacity: number, cutoff = 0.01) {
  element.style.transform = transformOf(at);
  element.style.opacity = String(opacity);
  element.style.visibility = opacity === 0 || opacity < cutoff ? "hidden" : "visible";
}

/** Put a trip's picture in place. Even the faintest part of it is drawn. */
function showTripView(element: HTMLElement | null, at: Camera, strength: number) {
  if (element) show(element, at, strength, 0);
}

/** The picture of another view as it zooms or fades away.
    Nothing in it can be clicked. */
function Ghost({
  shown,
  allLinks,
  at,
  camera,
  selected = null,
  toward,
  fromDoor,
}: {
  shown: Pick<Neighbor, "view" | "placed">;
  allLinks: boolean;
  at?: { current: HTMLDivElement | null };
  camera?: Camera;
  /** A box that stays marked, with its lines, while the picture fades. */
  selected?: string | null;
  toward?: string;
  fromDoor?: string;
}) {
  const { placed } = shown;
  const mark = selected && placed.at.has(selected) ? selected : null;
  const near = new Set<string>();
  for (const { src, dst } of mark ? shown.view.edges : []) {
    if (src === mark) near.add(dst);
    if (dst === mark) near.add(src);
  }
  if (mark) near.add(mark);
  return (
    <div class="world world-ghost" ref={at} style={camera && { transform: transformOf(camera) }} aria-hidden="true" data-view={shown.view.id}>
      <svg class="edges">
        {placed.wires
          .filter(({ edge }) => allLinks || !edge.implied || edge.src === mark || edge.dst === mark)
          .map(({ key, edge, d, tips, width, quietWidth }) => (
            <g
              key={key}
              class={`edge${!mark ? "" : edge.src === mark ? " edge-uses" : edge.dst === mark ? " edge-used" : " edge-off"}${edge.inferred_only ? " edge-guess" : ""}`}
            >
              <path class="edge-line" d={d} stroke-width={edge.src === mark || edge.dst === mark ? width : quietWidth} />
              {tips.map((tip) => (
                <path class="edge-tip" d={tip.d} />
              ))}
            </g>
          ))}
      </svg>
      {placed.ordered.map((node) => {
        const point = placed.at.get(node.id)!;
        const { name, fact, about } = placed.texts.get(node.id)!;
        return (
          <div
            key={node.id}
            class={`node${about ? " has-about" : ""}${placed.hubs.has(node.id) ? " is-hub" : ""}${node.id === mark || node.id === toward ? " is-selected" : ""}${node.id === fromDoor ? " is-trip-from" : ""}${!mark ? "" : near.has(node.id) ? " is-near" : " is-far"}`}
            style={`left:${point.x - placed.boxW / 2}px;top:${point.y - placed.boxH / 2}px;width:${placed.boxW}px;height:${placed.boxH}px`}
          >
            {node.starts && <StartMark />}
            <span class="node-name">{name}</span>
            {fact && <span class="node-fact">{fact}</span>}
            <svg class="node-open" viewBox="0 0 12 12">
              {node.id === toward && <path d="M4.5 2.5 8 6l-3.5 3.5" />}
            </svg>
            {about && <span class="node-about">{about}</span>}
          </div>
        );
      })}
    </div>
  );
}

/** A view that a trip of the map passes through, below the view that
    holds both ends of the trip. */
interface Leg extends Neighbor {
  /** Its box in the view above it. */
  point: Point;
  /** Its picture, while the trip draws it. */
  at: { current: HTMLDivElement | null };
}

/** A trip of the map from one view to another. It goes out of the first
    view into the view that holds both, and from there into the second. */
interface Trip {
  /** The view that holds both ends. */
  top: Neighbor & { at: { current: HTMLDivElement | null } };
  /** The views below `top` down to the view that was shown, outermost first. */
  leaving: Leg[];
  /** The views below `top` down to the view that is shown now. */
  entering: Leg[];
  /** The box that was selected in the view that was shown. */
  was: string | null;
}

/** The trip from the view `from` to the view `to`, when every view on
    the way is known. */
function planTrip(from: View, to: View, known: (viewId: string) => View | undefined, was: string | null): Trip | null {
  const a = from.breadcrumb.map((crumb) => crumb.id);
  const b = to.breadcrumb.map((crumb) => crumb.id);
  if (a[a.length - 1] !== from.id || b[b.length - 1] !== to.id) return null;
  let shared = 0;
  while (shared < a.length && shared < b.length && a[shared] === b[shared]) shared++;
  if (shared === 0) return null;
  const find = (id: string) => (id === from.id ? from : id === to.id ? to : known(id));
  const top = find(a[shared - 1]);
  if (!top || top.nodes.length === 0) return null;
  const legs = (ids: string[]): Leg[] | null => {
    const way: Leg[] = [];
    let above = top;
    for (const id of ids) {
      const view = find(id);
      const door = above.nodes.find((node) => node.opens === id);
      if (!view || !door || view.nodes.length === 0) return null;
      way.push({ view, placed: placedFor(view), door: door.id, point: placedFor(above).at.get(door.id)!, at: { current: null } });
      above = view;
    }
    return way;
  };
  const leaving = legs(a.slice(shared));
  const entering = legs(b.slice(shared));
  if (!leaving || !entering) return null;
  return { top: { view: top, placed: placedFor(top), door: "", at: { current: null } }, leaving, entering, was };
}

/** The camera of the outermost view of `legs` that goes with `camera`,
    the camera of the innermost one. */
function cameraAbove(camera: Camera, legs: Leg[], element: HTMLElement): Camera {
  return legs.reduceRight((now, leg) => outerCamera(now, leg.point, leg.placed, element), camera);
}

/** The small triangle on a box where the program starts, or that holds it. */
function StartMark() {
  return (
    <svg class="node-start" viewBox="0 0 8 8" aria-label="The program starts here">
      <title>The program starts here</title>
      <path d="M1.5 1 7 4 1.5 7z" />
    </svg>
  );
}

export function MapView({ view, selected, trace, marks, allLinks, onSelect, onOpen, onVisit, load, parent, known, guide, tools }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const world = useRef<HTMLDivElement>(null);
  const camera = useRef<Camera>({ k: 1, x: 0, y: 0 });
  /** While the map moves by itself: the running frame, and where it is going. */
  const motion = useRef<{ frame: number; to: Camera; trip?: true } | null>(null);
  const drag = useRef<{ pointer: number; startX: number; startY: number; fromX: number; fromY: number; moved: boolean } | null>(null);
  /** Set for a moment after a drag, so that the drag is not also a click. */
  const skipClick = useRef(false);
  const [hover, setHover] = useState<string | null>(null);
  /** The line the pointer is on. */
  const [hotLine, setHotLine] = useState<string | null>(null);
  /** After coming back out of a box: that box, marked for a moment. */
  const [cameFrom, setCameFrom] = useState<string | null>(null);
  /** The box of the tour's stop, marked for a moment when the map gets there. */
  const [landed, setLanded] = useState<string | null>(null);
  const guided = useRef(guide);
  guided.current = guide;
  /** The picture that the tour's stop was already brought into view for,
      when that picture arrived, and how long the map takes to get there. */
  const framed = useRef<{ placed: Placed; ms: number } | null>(null);
  /** The pictures and camera of the trip that is under way. */
  const [trip, setTrip] = useState<Trip | null>(null);
  const travel = useRef<{
    trip: Trip;
    now: Camera;
    startZoom: number;
    endZoom: number;
    leave: number;
    enter: number;
  } | null>(null);
  /** The picture of the last view while it fades away. */
  const [fading, setFading] = useState<{
    from: Pick<Neighbor, "view" | "placed">;
    to: View;
    camera: Camera;
    selected: string | null;
    scale: number;
  } | null>(null);
  /** The box that is selected in the view that is shown. */
  const held = useRef(selected);
  /** The view around this one, and the view inside the box that is being
      zoomed into. Each is drawn in a world of its own, tied to the camera. */
  const [up, setUp] = useState<Neighbor | null>(null);
  const [down, setDown] = useState<Neighbor | null>(null);
  const upWorld = useRef<HTMLDivElement>(null);
  const downWorld = useRef<HTMLDivElement>(null);
  /** A turn of the wheel that is still being played: the zoom it ends at,
      and the screen point it turns around. */
  const spin = useRef<{ frame: number; k: number; px: number; py: number; last: number; ease: number } | null>(null);
  const lastWheel = useRef(0);
  const rest = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  /** The box that the wheel is zooming at. */
  const wanted = useRef<string | null>(null);
  /** Set when the zoom asks for another view, until that view is shown. */
  const handoff = useRef<{ id: string; at: number } | null>(null);
  const leaving = useRef(false);
  /** After a change of level by zooming: what is left to tidy when the wheel rests. */
  const tidy = useRef<"in" | "out" | null>(null);
  /** Set by the wheel and cleared when the pointer moves: a box that only
      slid under a still pointer is not being pointed at. */
  const quiet = useRef(false);

  const placed = useMemo(() => placedFor(view), [view]);

  // A neighbor that was kept for another view is not used for this one.
  const upNow = up && view.nodes.length > 0 && up.view.nodes.some((node) => node.id === up.door && node.opens === view.id) ? up : null;
  const downNow = down && view.nodes.some((node) => node.id === down.door && node.opens === down.view.id) ? down : null;
  /** What the moving parts read: always the newest view and neighbors. */
  const scene = useRef({ view, placed, up: upNow, down: downNow });
  scene.current = { view, placed, up: upNow, down: downNow };
  const asked = useRef({ onOpen, load, parent });
  asked.current = { onOpen, load, parent };

  // A view that is entered from the view around it, or left for it, changes
  // into it by the zoom itself. A tour can travel through several views.
  const shown = useRef<{ view: View; placed: Placed } | null>(null);
  const joined = useRef<string | null>(null);
  let nextTrip: Trip | null = null;
  if (!shown.current || shown.current.view.id === view.id) held.current = selected;
  if (shown.current && shown.current.view.id !== view.id) {
    const last = shown.current.view;
    const related = last.nodes.some((node) => node.opens === view.id) || view.nodes.some((node) => node.opens === last.id);
    if (!related && guide !== null && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
      nextTrip = planTrip(last, view, known, held.current);
    }
    joined.current = (nextTrip || (related && last.nodes.length > 0 && view.nodes.length > 0)) ? view.id : null;
  }
  // Draw the starting picture in the same render that opens the next view.
  const picturesOnWay = nextTrip ?? (shown.current?.view.id === view.id ? trip : null);

  const apply = useCallback(() => {
    const element = viewport.current;
    const main = world.current;
    if (!element || !main) return;
    const going = travel.current;
    if (going) {
      const { trip, now: top } = going;
      // Give each view what it keeps as the picture inside its door grows.
      const side = (legs: Leg[], strength: number, endZoom: number, entering: boolean) => {
        let at = top;
        let weight = strength;
        let rest = strength;
        legs.forEach((leg, index) => {
          // A stop can start or end at a zoom smaller than the usual doorway.
          const end = at.k * endZoom / top.k;
          const inside = ramp(Math.min(OPEN_FROM, end * 0.8), Math.min(OPEN_AT, end), at.k);
          const outer = weight * (1 - inside);
          if (index === 0) rest = outer;
          else showTripView(legs[index - 1].at.current, at, outer);
          weight *= inside;
          at = innerCamera(at, leg.point, leg.placed, element);
        });
        if (!entering && legs.length) showTripView(legs[legs.length - 1].at.current, at, weight);
        return { at, weight, rest };
      };
      const left = side(trip.leaving, going.leave, going.startZoom, false);
      const right = side(trip.entering, going.enter, going.endZoom, true);
      const topStrength = left.rest + right.rest;
      showTripView(trip.top.at.current, top, topStrength);
      camera.current = right.at;
      main.style.transform = transformOf(right.at);
      main.style.opacity = String(trip.entering.length ? right.weight : topStrength);
      closeUp(element, right.at.k);
      for (const ghost of [upWorld.current, downWorld.current]) if (ghost) ghost.style.visibility = "hidden";
      return;
    }
    const now = camera.current;
    main.style.transform = transformOf(now);
    closeUp(element, now.k);
    if (motion.current?.trip) {
      main.style.opacity = "";
      for (const ghost of [upWorld.current, downWorld.current]) if (ghost) ghost.style.visibility = "hidden";
      return;
    }
    const { placed, up, down } = scene.current;
    let opacity = 1;
    if (up && upWorld.current) {
      const outer = outerCamera(now, up.placed.at.get(up.door)!, placed, element);
      const part = progress(outer.k);
      show(upWorld.current, outer, outerOpacity(part));
      opacity *= innerOpacity(part);
    }
    if (down && downWorld.current) {
      const part = progress(now.k);
      show(downWorld.current, innerCamera(now, placed.at.get(down.door)!, down.placed, element), innerOpacity(part));
      opacity *= outerOpacity(part);
    }
    main.style.opacity = opacity < 1 ? String(opacity) : "";
  }, []);

  /** Stop a move that the map is making by itself. A trip ends at its
      destination so the camera does not get left zoomed out. */
  const halt = useCallback(() => {
    const going = motion.current;
    if (!going) return;
    cancelAnimationFrame(going.frame);
    motion.current = null;
    if (travel.current) {
      travel.current = null;
      setTrip(null);
    }
    if (going.trip) {
      camera.current = going.to;
      apply();
    }
  }, [apply]);

  /** Stop every move, also a turn of the wheel that is still being played. */
  const still = useCallback(() => {
    halt();
    if (spin.current) cancelAnimationFrame(spin.current.frame);
    spin.current = null;
  }, [halt]);

  /** The lowest and highest zoom of this view. Past them lies another view. */
  const limits = useCallback(() => {
    const element = viewport.current;
    const { placed, up, down } = scene.current;
    const whole = (element && fitOf(placed, element)?.k) || MIN_ZOOM;
    // The zoom at which the view around this one takes over.
    const leave = whole * (OPEN_FROM / OPEN_AT);
    return {
      leave,
      low: up ? leave * 0.7 : asked.current.parent ? leave : MIN_ZOOM,
      high: down ? OPEN_AT * 1.3 : OPEN_AT,
    };
  }, []);

  /** After the camera moved in `direction` (above 0: zooming in): change
      to the view inside the box, or to the view around this one, when the
      zoom has reached it. True when it did. */
  const check = useCallback(
    (direction: number): boolean => {
      const element = viewport.current;
      if (!element || direction === 0) return false;
      if (handoff.current && performance.now() - handoff.current.at < 400) return false;
      const now = camera.current;
      const { placed, up, down } = scene.current;
      let next: Neighbor | null = null;
      if (direction > 0) {
        if (down && now.k >= OPEN_AT - 1e-6) next = down;
      } else if (up) {
        if (outerCamera(now, up.placed.at.get(up.door)!, placed, element).k <= OPEN_FROM + 1e-6) next = up;
      } else if (asked.current.parent && !leaving.current && now.k <= limits().leave * 1.001) {
        // The view around this one has no box for it, so there is no
        // picture to change into. It is opened like any other view.
        leaving.current = true;
        asked.current.onOpen(asked.current.parent);
        return true;
      }
      if (!next) return false;
      handoff.current = { id: next.view.id, at: performance.now() };
      asked.current.onOpen(next.view.id, next.view);
      return true;
    },
    [limits],
  );

  /** Move the map to `to` in a short, smooth move, so the eye can follow. */
  const glide = useCallback(
    (to: Camera, duration = GLIDE_MS) => {
      still();
      const from = camera.current;
      const direction = Math.sign(to.k - from.k);
      if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
        camera.current = to;
        apply();
        check(direction);
        return;
      }
      const start = performance.now();
      const step = (now: number) => {
        const part = clamp((now - start) / duration, 0, 1);
        // Fast at first, slow at the end.
        const eased = 1 - (1 - part) ** 3;
        camera.current = {
          k: from.k + (to.k - from.k) * eased,
          x: from.x + (to.x - from.x) * eased,
          y: from.y + (to.y - from.y) * eased,
        };
        apply();
        // In another view the place this move was going to means nothing.
        const more = !check(direction) && part < 1;
        motion.current = more ? { frame: requestAnimationFrame(step), to } : null;
      };
      motion.current = { frame: requestAnimationFrame(step), to };
    },
    [apply, still, check],
  );

  /** Travel inside this view and give how long it takes. */
  const travelTo = useCallback(
    (start: Camera, to: Camera): number => {
      const element = viewport.current;
      if (!element) return 0;
      if (motion.current) cancelAnimationFrame(motion.current.frame);
      motion.current = null;
      if (spin.current) cancelAnimationFrame(spin.current.frame);
      spin.current = null;
      // Boxes that slide under a still pointer are not being pointed at.
      quiet.current = true;
      setHover(null);
      setHotLine(null);
      if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
        camera.current = to;
        apply();
        return 0;
      }
      const { clientWidth: width, clientHeight: height } = element;
      const path = zoomPath(start, to, width, height);
      const ms = clamp(300 + path.seconds * 400, TRIP_MIN_MS, TRIP_MAX_MS);
      const begin = performance.now();
      const step = (time: number) => {
        const part = clamp((time - begin) / ms, 0, 1);
        camera.current = part < 1 ? path.at(easeInOut(part)) : to;
        motion.current = part < 1 ? { frame: requestAnimationFrame(step), to, trip: true } : null;
        apply();
      };
      motion.current = { frame: requestAnimationFrame(step), to, trip: true };
      apply();
      return ms;
    },
    [apply],
  );

  /** Travel out to the view that holds both ends, then into the next stop. */
  const makeTrip = useCallback(
    (trip: Trip, to: Camera, element: HTMLElement): number => {
      const start = cameraAbove(camera.current, trip.leaving, element);
      const end = cameraAbove(to, trip.entering, element);
      const { clientWidth: width, clientHeight: height } = element;
      const { bounds } = trip.top.placed;
      const k = Math.min(width / bounds.w, height / bounds.h, 1.1, start.k, end.k) / TRIP_OVER;
      const middle = middleOf(trip.top.placed);
      const whole = { k, x: width / 2 - middle.x * k, y: height / 2 - middle.y * k };
      const path = pathThrough(start, whole, end, width, height);
      const ms = clamp(300 + path.seconds * 400, TRIP_MIN_MS, TRIP_MAX_MS);
      const going = { trip, now: start, startZoom: start.k, endZoom: end.k, leave: 1, enter: 0 };
      travel.current = going;
      setTrip(trip);
      quiet.current = true;
      setHover(null);
      setHotLine(null);
      const begin = performance.now();
      const step = (time: number) => {
        const part = clamp((time - begin) / ms, 0, 1);
        if (part === 1) {
          halt();
          return;
        }
        going.now = path.at(part);
        going.enter = ramp(path.turn - 0.1, path.turn + 0.1, part);
        going.leave = 1 - going.enter;
        motion.current = { frame: requestAnimationFrame(step), to, trip: true };
        apply();
      };
      motion.current = { frame: requestAnimationFrame(step), to, trip: true };
      apply();
      return ms;
    },
    [apply, halt],
  );

  const wholeView = useCallback((): Camera | null => {
    const element = viewport.current;
    return element ? fitOf(scene.current.placed, element) : null;
  }, []);

  /** Where the map rests in this view. A view that fits the window with
      its names still easy to read is shown whole, so no box is cut off.
      Bigger views are shown at the zoom `k`, where the names can be read, on the
      box `focus` or at the top of the picture, and the user moves from there. */
  const home = useCallback(
    (focus: string | null, k = READABLE_ZOOM): Camera | null => {
      const element = viewport.current;
      const whole = wholeView();
      if (!element || !whole || whole.k >= WHOLE_ZOOM) return whole;
      const { bounds, at } = scene.current.placed;
      // Without a box to show, the map opens where the program starts.
      const start = scene.current.view.nodes.find((node) => node.starts)?.id;
      const point = at.get(focus ?? start ?? "");
      const top = MARGIN - bounds.y * k;
      if (!point) return { k, x: (element.clientWidth - bounds.w * k) / 2 - bounds.x * k, y: top };
      // The top of the picture when the box is seen from there, else the box in the middle.
      const seen = point.y * k + top + scene.current.placed.boxH * k <= element.clientHeight - MARGIN;
      return { k, x: element.clientWidth / 2 - point.x * k, y: seen ? top : element.clientHeight / 2 - point.y * k };
    },
    [wholeView],
  );

  /** When the wheel or the hand rests: do not leave the map halfway
      between two views, and bring a view that was just reached into the
      window. */
  const settle = useCallback(() => {
    const element = viewport.current;
    if (!element || drag.current || motion.current || spin.current) return;
    const now = camera.current;
    const { placed, up, down } = scene.current;
    const midX = element.clientWidth / 2;
    const midY = element.clientHeight / 2;
    if (down) {
      const part = progress(now.k);
      if (part > 0.1 && part < 1) {
        const door = placed.at.get(down.door)!;
        tidy.current = null;
        if (part >= 0.45) glide({ k: OPEN_AT, x: midX - door.x * OPEN_AT, y: midY - door.y * OPEN_AT }, PASSAGE_MS);
        else glide(around(now, door.x * now.k + now.x, door.y * now.k + now.y, OPEN_FROM / now.k), PASSAGE_MS);
        return;
      }
    }
    const whole = fitOf(placed, element);
    if (up && whole) {
      const outer = outerCamera(now, up.placed.at.get(up.door)!, placed, element);
      const part = progress(outer.k);
      if (part > 0 && part < 0.75) {
        const middle = middleOf(placed);
        if (part >= 0.45) glide(whole, PASSAGE_MS);
        else glide(around(now, middle.x * now.k + now.x, middle.y * now.k + now.y, (OPEN_FROM / outer.k) * 0.999), PASSAGE_MS);
        return;
      }
    }
    const reached = tidy.current;
    tidy.current = null;
    if (reached === "in" && whole && now.k <= whole.k * 1.1) glide(whole, PASSAGE_MS);
    if (reached === "out") {
      const to = home(down?.door ?? null);
      if (to && now.k > to.k) glide(to, PASSAGE_MS);
    }
  }, [glide, home]);

  const settleSoon = useCallback(
    (wait: number) => {
      clearTimeout(rest.current);
      rest.current = setTimeout(settle, wait);
    },
    [settle],
  );

  // Where the map starts when a view opens.
  const selectedOnArrival = useRef(selected);
  selectedOnArrival.current = selected;
  // A new stop can replace a picture that is still fading.
  useLayoutEffect(() => setFading(null), [guide, selected, placed]);

  useLayoutEffect(() => {
    // Start from the camera that was just shown during a move inside one view.
    if (motion.current?.trip && !travel.current) {
      cancelAnimationFrame(motion.current.frame);
      motion.current = null;
    }
    halt();
    setHover(null);
    setHotLine(null);
    const before = shown.current && shown.current.view.id !== view.id ? shown.current : null;
    shown.current = { view, placed };
    const byZoom = handoff.current?.id === view.id;
    // A stop of the tour is shown a little closer, and arrives more slowly.
    const touring = guided.current !== null;
    const zoom = touring ? STOP_ZOOM : READABLE_ZOOM;
    framed.current = touring ? { placed, ms: PASSAGE_MS } : null;
    handoff.current = null;
    leaving.current = false;
    wanted.current = null;
    const element = viewport.current;
    if (!element) return;
    // The box this view was entered through, when the last view was the
    // one around it. And the box the user came back out of, when the last
    // view was inside this one.
    const door = before?.view.nodes.find((node) => node.opens === view.id);
    const exit = before && !door ? view.nodes.find((node) => node.opens === before.view.id) : undefined;
    if (before && before.view.nodes.length > 0 && view.nodes.length > 0 && (door || exit)) {
      // The two views are one place. The camera is changed to the same
      // place in the new view, and the last view stays as its neighbor,
      // so nothing on the screen jumps.
      const old = camera.current;
      const to = door
        ? innerCamera(old, before.placed.at.get(door.id)!, placed, element)
        : outerCamera(old, placed.at.get(exit!.id)!, before.placed, element);
      if (spin.current) spin.current.k *= to.k / old.k;
      camera.current = to;
      if (door) {
        setUp({ view: before.view, placed: before.placed, door: door.id });
        setDown(null);
      } else {
        wanted.current = exit!.id;
        setDown({ view: before.view, placed: before.placed, door: exit!.id });
        setUp(null);
      }
      apply();
      if (byZoom) {
        // The wheel goes on from here. When it rests, the view is tidied.
        tidy.current = door ? "in" : "out";
        if (!spin.current) settleSoon(WHEEL_REST_MS);
        setCameFrom(null);
        return;
      }
      // When the wheel did not start the move, the map plays the zoom.
      still();
      tidy.current = null;
      const rests = home(selectedOnArrival.current ?? exit?.id ?? null, zoom);
      if (rests) glide(rests, PASSAGE_MS);
      setCameFrom(exit?.id ?? null);
      if (!exit) return;
      const timer = setTimeout(() => setCameFrom(null), 1600);
      return () => clearTimeout(timer);
    }
    still();
    tidy.current = null;
    setUp(null);
    setDown(null);
    setCameFrom(null);
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const to = home(selectedOnArrival.current, zoom);
    if (to && nextTrip) {
      framed.current = { placed, ms: makeTrip(nextTrip, to, element) };
      return;
    }
    if (touring && !reduced && before && before.view.nodes.length > 0) {
      const depth = view.breadcrumb.length - before.view.breadcrumb.length;
      setFading({
        from: before,
        to: view,
        camera: camera.current,
        selected: held.current,
        scale: 1 + Math.sign(depth) * 0.04,
      });
    }
    if (!to) return;
    const ms = touring ? TOUR_FADE_MS : GLIDE_MS;
    if (touring) framed.current = { placed, ms };
    // The view arrives a little smaller and grows to its size.
    const small = reduced ? 1 : touring ? 0.92 : 0.96;
    const midX = element.clientWidth / 2;
    const midY = element.clientHeight / 2;
    camera.current = { k: to.k * small, x: midX - (midX - to.x) * small, y: midY - (midY - to.y) * small };
    apply();
    glide(to, ms);
  }, [placed]);

  // The view around this one is fetched ahead, so zooming out can show it.
  useEffect(() => {
    if (!parent || view.nodes.length === 0) return;
    let alive = true;
    load(parent).then((outer) => {
      const door = outer?.nodes.find((node) => node.opens === view.id);
      if (!alive || !outer || !door) return;
      setUp((old) => (old && old.view === outer && old.door === door.id ? old : { view: outer, placed: placedFor(outer), door: door.id }));
    });
    return () => {
      alive = false;
    };
  }, [view, parent, load]);

  // A neighbor that was just drawn is put in its place before it is seen.
  useLayoutEffect(apply, [upNow, downNow, picturesOnWay, apply]);

  useEffect(
    () => () => {
      still();
      clearTimeout(rest.current);
    },
    [still],
  );

  // The tour brings each of its stops into view: the stop's box, or the
  // whole view when the stop is about no single box. The box is marked for
  // a moment once the map is there.
  useEffect(() => {
    const element = viewport.current;
    if (guide === null || !element) return;
    let wait = PASSAGE_MS;
    if (framed.current?.placed === placed) {
      // This view has just arrived, and it arrived at the stop.
      wait = framed.current.ms;
      framed.current = null;
    } else {
      const to = home(selected, STOP_ZOOM);
      if (!to) return;
      if (travel.current) halt();
      const from = camera.current;
      const there = Math.abs(Math.log(to.k / from.k)) < 0.01 && Math.hypot(to.x - from.x, to.y - from.y) < 2;
      wait = motion.current?.trip || !there ? travelTo(from, to) : 0;
    }
    if (!selected || !placed.at.has(selected)) return;
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    let timer = setTimeout(
      () => {
        setLanded(selected);
        timer = setTimeout(() => setLanded(null), LANDED_MS);
      },
      reduced ? 0 : wait,
    );
    return () => {
      clearTimeout(timer);
      setLanded(null);
    };
  }, [guide, selected, placed, travelTo, home, halt]);

  // Selecting a box that is outside the window (from the search or a list
  // in the panel) brings it into the window.
  useEffect(() => {
    const element = viewport.current;
    const point = selected ? placed.at.get(selected) : undefined;
    if (!element || !point || guided.current !== null) return;
    const { k, x, y } = motion.current?.to ?? camera.current;
    const left = point.x * k + x;
    const top = point.y * k + y;
    const padX = (placed.boxW / 2) * k + 24;
    const padY = (placed.boxH / 2) * k + 24;
    const inside =
      left - padX >= 0 && left + padX <= element.clientWidth && top - padY >= 0 && top + padY <= element.clientHeight;
    if (!inside) glide({ k, x: element.clientWidth / 2 - point.x * k, y: element.clientHeight / 2 - point.y * k });
  }, [selected, placed, glide]);

  useEffect(() => {
    tools.current = {
      zoom: (factor) => {
        const element = viewport.current;
        if (!element) return;
        // A second press during the move adds to the first.
        const from = motion.current?.to ?? camera.current;
        // Out of a view that is a box in the view around it, a press goes
        // all the way out, as a turn of the wheel does. A smaller step
        // would be undone when the map settles: less than half of the way
        // out goes back in.
        const { placed, up } = scene.current;
        if (factor < 1 && up) {
          const door = up.placed.at.get(up.door)!;
          const step = around(from, element.clientWidth / 2, element.clientHeight / 2, factor);
          if (progress(outerCamera(step, door, placed, element).k) < 0.75) {
            const outer = outerCamera(from, door, placed, element);
            const middle = middleOf(placed);
            glide(around(from, middle.x * from.k + from.x, middle.y * from.k + from.y, (OPEN_FROM / outer.k) * 0.999), PASSAGE_MS);
            return;
          }
        }
        const { low, high } = limits();
        const to = clamp(from.k * factor, Math.min(low, from.k), Math.min(high, Math.max(OPEN_AT, from.k)));
        glide(around(from, element.clientWidth / 2, element.clientHeight / 2, to / from.k));
        settleSoon(GLIDE_MS + WHEEL_REST_MS);
      },
      fit: () => {
        const element = viewport.current;
        const { placed, up } = scene.current;
        let all = element && fitOf(placed, element, true);
        if (!element || !all) return;
        // Below the zoom that shows this view whole, the view around it
        // starts to show through, or takes over. Fit never goes there: the
        // places outside the view may then stay partly off screen.
        const whole = fitOf(placed, element);
        if ((up || asked.current.parent) && whole && all.k < whole.k) {
          const middle = { x: placed.all.x + placed.all.w / 2, y: placed.all.y + placed.all.h / 2 };
          all = { k: whole.k, x: element.clientWidth / 2 - middle.x * whole.k, y: element.clientHeight / 2 - middle.y * whole.k };
        }
        // A view too big for the window is first shown as small as its
        // names can still be read (10 px). A second press shows every box,
        // however small.
        const readable = all.k >= WHOLE_ZOOM ? all : home(null, WHOLE_ZOOM);
        const now = motion.current?.to ?? camera.current;
        const there =
          readable !== null &&
          Math.abs(Math.log(now.k / readable.k)) < 0.01 &&
          Math.hypot(now.x - readable.x, now.y - readable.y) < 2;
        glide(there || !readable ? all : readable);
      },
    };
    return () => {
      tools.current = null;
    };
  }, [tools, glide, home, limits, settleSoon]);

  // The wheel listener is added by hand because it must be allowed to stop
  // the page from scrolling, which the normal `onWheel` is not.
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;

    /** Choose the box that the wheel is zooming at, and get what is inside it. */
    const aim = (px: number, py: number) => {
      const { view, placed, down } = scene.current;
      const { k, x, y } = camera.current;
      // While the inside of a box is showing, the zoom stays with that box.
      if (down && k > OPEN_FROM) return;
      const reachX = placed.boxW / 2 + 28 / k;
      const reachY = placed.boxH / 2 + 28 / k;
      const under = view.nodes.find((node) => {
        const point = placed.at.get(node.id)!;
        return node.opens && Math.abs((px - x) / k - point.x) <= reachX && Math.abs((py - y) / k - point.y) <= reachY;
      });
      const id = under?.id ?? null;
      if (id === wanted.current) return;
      wanted.current = id;
      if (!under?.opens) {
        setDown(null);
        return;
      }
      asked.current.load(under.opens).then((inner) => {
        if (!inner || inner.nodes.length === 0) return;
        if (wanted.current !== id || scene.current.view !== view) return;
        setDown({ view: inner, placed: placedFor(inner), door: under.id });
      });
    };

    /** Play one frame of the turn of the wheel. */
    const turn = (time: number) => {
      const turning = spin.current;
      if (!turning) return;
      const now = camera.current;
      const part = turning.ease > 0 ? 1 - Math.exp(-Math.max(1, time - turning.last) / turning.ease) : 1;
      turning.last = time;
      let k = now.k * (turning.k / now.k) ** part;
      if (Math.abs(Math.log(turning.k / k)) < 0.003) k = turning.k;
      const done = k === turning.k;
      camera.current = around(now, turning.px, turning.py, k / now.k);
      apply();
      check(Math.sign(k - now.k));
      if (done) {
        spin.current = null;
        settleSoon(WHEEL_REST_MS);
      } else {
        turning.frame = requestAnimationFrame(turn);
      }
    };

    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const box = element.getBoundingClientRect();
      const px = event.clientX - box.left;
      const py = event.clientY - box.top;
      // A pinch on a trackpad arrives as a wheel event with ctrlKey set.
      // The fingers are on it, so it is followed at once.
      const pinch = event.ctrlKey;
      // A mouse wheel may count in lines or pages instead of pixels. One
      // click of it is capped, so a fast spin does not dive through a
      // level at once; a trackpad sends many small steps and is not.
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 400 : 1;
      const delta = pinch ? event.deltaY : clamp(event.deltaY * unit, -WHEEL_STEP_MAX, WHEEL_STEP_MAX);
      const factor = Math.exp(-delta * (pinch ? 0.01 : 0.0018));
      halt();
      lastWheel.current = performance.now();
      // The picture moves under the pointer. That is not pointing at things.
      quiet.current = true;
      setHover(null);
      setHotLine(null);
      aim(px, py);
      const { low, high } = limits();
      const from = spin.current?.k ?? camera.current.k;
      const k = clamp(from * factor, Math.min(low, from), Math.max(high, from));
      const ease = pinch || matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : WHEEL_EASE_MS;
      if (spin.current) Object.assign(spin.current, { k, px, py, ease });
      else spin.current = { k, px, py, ease, last: performance.now(), frame: requestAnimationFrame(turn) };
      settleSoon(WHEEL_REST_MS);
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [apply, halt, check, limits, settleSoon]);

  // When a box that is off screen gets the keyboard focus, the browser
  // scrolls the viewport to show it. Turn that scroll into a move of the
  // map, so the camera stays the one thing that says where the map is.
  const onScroll = () => {
    const element = viewport.current;
    if (!element || (element.scrollLeft === 0 && element.scrollTop === 0)) return;
    halt();
    const now = camera.current;
    camera.current = { ...now, x: now.x - element.scrollLeft, y: now.y - element.scrollTop };
    element.scrollLeft = 0;
    element.scrollTop = 0;
    apply();
  };

  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0) return;
    still();
    tidy.current = null;
    const { x, y } = camera.current;
    drag.current = { pointer: event.pointerId, startX: event.clientX, startY: event.clientY, fromX: x, fromY: y, moved: false };
  };

  const onPointerMove = (event: PointerEvent) => {
    quiet.current = false;
    const current = drag.current;
    if (!current || current.pointer !== event.pointerId) return;
    const dx = event.clientX - current.startX;
    const dy = event.clientY - current.startY;
    if (!current.moved) {
      // A few pixels of wobble during a click is not a drag.
      if (Math.hypot(dx, dy) < 4) return;
      current.moved = true;
      viewport.current?.setPointerCapture(event.pointerId);
      viewport.current?.classList.add("is-dragging");
      setHover(null);
      setHotLine(null);
    }
    camera.current = { ...camera.current, x: current.fromX + dx, y: current.fromY + dy };
    apply();
  };

  const onPointerUp = (event: PointerEvent) => {
    const current = drag.current;
    if (!current || current.pointer !== event.pointerId) return;
    drag.current = null;
    settleSoon(WHEEL_REST_MS);
    if (current.moved) {
      viewport.current?.classList.remove("is-dragging");
      skipClick.current = true;
      setTimeout(() => (skipClick.current = false), 0);
    }
  };

  const clickNode = (node: ViewNode) => {
    if (skipClick.current) return;
    // First click shows the details. A click on the box that is already
    // selected goes inside it.
    if (node.id === selected && node.opens) onOpen(node.opens);
    else if (node.id === selected && node.goes_to) onVisit(node.goes_to, node.id.slice("outside:".length));
    else onSelect(node.id);
  };

  const clickBackground = (event: MouseEvent) => {
    if (skipClick.current) return;
    if ((event.target as HTMLElement).closest(".node")) return;
    onSelect(null);
  };

  // The box the user is pointing at (or has selected), and its neighbors.
  const active = (hover && placed.at.has(hover) ? hover : null) ?? selected;
  const near = useMemo(() => {
    if (!active || !placed.at.has(active)) return null;
    const ids = new Set([active]);
    for (const edge of [...view.edges, ...(view.outside_edges ?? [])]) {
      if (edge.src === active) ids.add(edge.dst);
      if (edge.dst === active) ids.add(edge.src);
    }
    return ids;
  }, [active, placed, view.edges, view.outside_edges]);

  // The way from the start of the program to the selected thing: the boxes
  // of this view it passes, numbered in order, and the lines between them.
  const traced = useMemo(() => {
    if (!trace) return null;
    const boxes: string[] = [];
    // Each box is numbered like its first step in the panel's line, which
    // starts at the start of the program even when this view does not.
    const number = new Map<string, number>();
    trace.steps.forEach((step, index) => {
      if (!step.box_id || !placed.at.has(step.box_id) || boxes[boxes.length - 1] === step.box_id) return;
      boxes.push(step.box_id);
      if (!number.has(step.box_id)) number.set(step.box_id, index + 1);
    });
    // All of it inside one box: there is no way across this view to show.
    if (boxes.length < 2) return null;
    const lines = new Set<string>();
    for (let index = 1; index < boxes.length; index++) {
      lines.add(`${boxes[index - 1]}>${boxes[index]}`);
      lines.add(`${boxes[index]}>${boxes[index - 1]}`);
    }
    return { step: number, lines };
  }, [trace, placed]);

  // When part of that way is outside the window, the map moves to show all
  // of it, zooming out only as far as names stay easy to read.
  useEffect(() => {
    const element = viewport.current;
    if (!element || !traced || guided.current !== null) return;
    const points = [...traced.step.keys()].map((id) => placed.at.get(id)!);
    const left = Math.min(...points.map((p) => p.x)) - placed.boxW / 2;
    const right = Math.max(...points.map((p) => p.x)) + placed.boxW / 2;
    const top = Math.min(...points.map((p) => p.y)) - placed.boxH / 2;
    const bottom = Math.max(...points.map((p) => p.y)) + placed.boxH / 2;
    const now = motion.current?.to ?? camera.current;
    const pad = 24;
    const inside =
      left * now.k + now.x >= pad &&
      right * now.k + now.x <= element.clientWidth - pad &&
      top * now.k + now.y >= pad &&
      bottom * now.k + now.y <= element.clientHeight - pad;
    if (inside) return;
    const fits = Math.min((element.clientWidth - MARGIN * 2) / (right - left), (element.clientHeight - MARGIN * 2) / (bottom - top));
    const k = clamp(fits, WHOLE_ZOOM, Math.max(now.k, WHOLE_ZOOM));
    glide({
      k,
      x: element.clientWidth / 2 - ((left + right) / 2) * k,
      y: element.clientHeight / 2 - ((top + bottom) / 2) * k,
    });
  }, [traced, placed, glide]);

  // Which lines are drawn, and how. At rest: the lines that no path of
  // other lines explains, in gray. With a box pointed at or selected: all
  // of that box's lines, colored by direction, and the rest stepped back.
  const lines = useMemo(() => {
    const drawn = [];
    const outer = new Set(placed.outerWires);
    for (const one of [...placed.wires, ...placed.outerWires]) {
      const { edge } = one;
      const touches = edge.src === active || edge.dst === active;
      const hot = one.key === hotLine;
      const onWay = traced?.lines.has(one.key) ?? false;
      // A line to a place outside the view shows only with one of its boxes.
      if (outer.has(one) && !touches && !hot) continue;
      if (edge.implied && !allLinks && !touches && !hot && !onWay) continue;
      // Seen from the active box: a line to something it uses, or a line
      // from something that uses it. A two-way line takes its stronger side.
      const state = !near ? "" : !touches ? "-off" : edge.src === active ? "-uses" : "-used";
      const tips = one.tips.map((tip) => ({
        d: tip.d,
        state: !near || !touches ? state : tip.at === active ? "-used" : "-uses",
      }));
      // Only the lines being looked at are drawn at full strength.
      const width = hot || touches || onWay ? one.width : one.quietWidth;
      drawn.push({ ...one, state, tips, hot, onWay, width, order: Number(touches) + 2 * Number(onWay) + 4 * Number(hot) });
    }
    // Highlighted lines are drawn last, so they lie on top.
    return drawn.sort((a, b) => a.order - b.order);
  }, [placed, active, near, allLinks, hotLine, traced]);
  const hot = lines.find((line) => line.hot);

  return (
    <div class="map">
      <div
        class="map-viewport"
        ref={viewport}
        style={{ "--tour-fade-time": `${TOUR_FADE_MS}ms` }}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onClick={clickBackground}
        onScroll={onScroll}
      >
        {upNow && <Ghost key={upNow.view.id} shown={upNow} allLinks={allLinks} at={upWorld} />}
        {picturesOnWay && picturesOnWay.entering.length > 0 && (
          <Ghost
            key={`trip:${picturesOnWay.top.view.id}`}
            shown={picturesOnWay.top}
            allLinks={allLinks}
            at={picturesOnWay.top.at}
            toward={picturesOnWay.entering[0].door}
            fromDoor={picturesOnWay.leaving[0]?.door}
          />
        )}
        {picturesOnWay?.entering.slice(0, -1).map((leg) => (
          <Ghost key={`trip:${leg.view.id}`} shown={leg} allLinks={allLinks} at={leg.at} />
        ))}
        <div class="world" ref={world}>
          {/* The key makes a fresh element per view, which replays the short arrival animation. */}
          <div
            class={`world-inner${joined.current === view.id ? " is-joined" : ""}${guide !== null ? " is-guided" : ""}`}
            key={view.id}
          >
            <svg class="edges" aria-hidden="true">
              {lines.map(({ key, edge, d, tips, state, hot, onWay, width }) => (
                <g
                  key={key}
                  class={`edge edge${state}${onWay ? " edge-way" : ""}${hot ? " edge-hot" : ""}${edge.inferred_only ? " edge-guess" : ""}`}
                >
                  <path class="edge-line" d={d} stroke-width={width} />
                  {tips.map((tip) => (
                    <path class={`edge-tip edge-tip${tip.state}`} d={tip.d} />
                  ))}
                  {/* A wide invisible copy, so the line is easy to point at. */}
                  <path
                    class="edge-hit"
                    d={d}
                    onPointerEnter={() => !drag.current?.moved && !quiet.current && setHotLine(key)}
                    onPointerLeave={() => setHotLine(null)}
                  />
                </g>
              ))}
              {hot && (
                <text class="edge-label" x={hot.mid.x} y={hot.mid.y - (hot.edge.back_count > 0 ? 8 : 0)}>
                  <tspan x={hot.mid.x}>
                    {linkSentence(
                      placed.texts.get(hot.edge.src)?.name ?? "",
                      placed.texts.get(hot.edge.dst)?.name ?? "",
                      hot.edge.kinds,
                      hot.edge.count,
                    )}
                  </tspan>
                  {hot.edge.back_count > 0 && (
                    <tspan x={hot.mid.x} dy="16">
                      {linkSentence(
                        placed.texts.get(hot.edge.dst)?.name ?? "",
                        placed.texts.get(hot.edge.src)?.name ?? "",
                        hot.edge.back_kinds,
                        hot.edge.back_count,
                      )}
                    </tspan>
                  )}
                </text>
              )}
            </svg>

            {placed.ordered.map((node) => {
              const point = placed.at.get(node.id)!;
              const { name, fact, about } = placed.texts.get(node.id)!;
              const classes = ["node"];
              const fromDoor = picturesOnWay?.top.view.id === view.id && node.id === picturesOnWay.leaving[0]?.door;
              if (fromDoor) classes.push("is-trip-from");
              if (about) classes.push("has-about");
              if (placed.hubs.has(node.id)) classes.push("is-hub");
              if (node.id === selected) classes.push("is-selected");
              if (node.id === cameFrom) classes.push("is-from");
              if (node.id === landed) classes.push("is-stop");
              const step = traced?.step.get(node.id);
              if (step !== undefined) classes.push("is-on-way");
              if (near) classes.push(near.has(node.id) || step !== undefined || fromDoor ? "is-near" : "is-far");
              const mark = marks?.get(node.id);
              const badge = mark ? markWords(mark, holdsFiles(node.kind)) : null;
              if (mark) classes.push(mark.changed ? "is-changed" : "is-affected");
              else if (marks && marks.size > 0) classes.push("is-plain");
              return (
                <button
                  key={node.id}
                  type="button"
                  class={classes.join(" ")}
                  style={`left:${point.x - placed.boxW / 2}px;top:${point.y - placed.boxH / 2}px;width:${placed.boxW}px;height:${placed.boxH}px`}
                  title={(badge ? `${node.label} (${badge})` : node.label) + (node.opens ? "\nClick again, or zoom in, to look inside" : "")}
                  aria-pressed={node.id === selected}
                  onClick={() => clickNode(node)}
                  onPointerEnter={() => {
                    if (drag.current?.moved || quiet.current) return;
                    setHover(node.id);
                    // Fetched ahead, so going inside does not have to wait.
                    if (node.opens) load(node.opens);
                  }}
                  onPointerLeave={() => setHover(null)}
                >
                  {step !== undefined && <span class="node-step">{step}</span>}
                  {node.starts && step === undefined && <StartMark />}
                  <span class="node-name">{name}</span>
                  {fact && <span class="node-fact">{fact}</span>}
                  {/* Shown while the box is pointed at or selected: it can be opened. */}
                  <svg class="node-open" viewBox="0 0 12 12" aria-hidden="true">
                    {node.opens && <path d="M4.5 2.5 8 6l-3.5 3.5" />}
                  </svg>
                  {about && <span class="node-about">{about}</span>}
                  {mark && <span class={`mark ${mark.changed ? "mark-changed" : "mark-affected"} node-mark`}>{badge}</span>}
                </button>
              );
            })}

            {placed.outside.map((node) => {
              const point = placed.at.get(node.id)!;
              const { name, about } = placed.texts.get(node.id)!;
              const classes = ["node", "node-outside"];
              if (about) classes.push("has-about");
              if (node.id === selected) classes.push("is-selected");
              if (near) classes.push(near.has(node.id) ? "is-near" : "is-far");
              return (
                <button
                  key={node.id}
                  type="button"
                  class={classes.join(" ")}
                  style={`left:${point.x - placed.boxW / 2}px;top:${point.y - placed.boxH / 2}px;width:${placed.boxW}px;height:${placed.boxH}px`}
                  title={`${node.label}\nOutside this view${node.goes_to ? ". Click again to go there" : ""}`}
                  aria-pressed={node.id === selected}
                  onClick={() => clickNode(node)}
                  onPointerEnter={() => {
                    if (drag.current?.moved || quiet.current) return;
                    setHover(node.id);
                  }}
                  onPointerLeave={() => setHover(null)}
                >
                  <span class="node-name">{name}</span>
                  {about && <span class="node-about">{about}</span>}
                </button>
              );
            })}
          </div>
        </div>
        {picturesOnWay?.leaving.map((leg, index) => (
          <Ghost
            key={`trip:${leg.view.id}`}
            shown={leg}
            allLinks={allLinks}
            at={leg.at}
            selected={index === picturesOnWay.leaving.length - 1 ? picturesOnWay.was : null}
          />
        ))}
        {fading?.to === view && (
          <div
            key={view.id}
            class={`world-fading${fading.camera.k >= DETAIL_ZOOM ? " is-close" : ""}`}
            style={{ "--end-scale": fading.scale }}
            onAnimationEnd={() => setFading((current) => current === fading ? null : current)}
          >
            <Ghost shown={fading.from} allLinks={allLinks} camera={fading.camera} selected={fading.selected} />
          </div>
        )}
        {downNow && <Ghost key={downNow.view.id} shown={downNow} allLinks={allLinks} at={downWorld} />}
        {view.nodes.length === 0 && <p class="map-empty">There is nothing inside this part of the project.</p>}
      </div>

    </div>
  );
}
