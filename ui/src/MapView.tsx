// The map: boxes for the things in one view, arrows for what uses what.
//
// The boxes are ordinary HTML buttons (so text stays sharp and the keyboard
// works) placed inside one "world" element. Moving and zooming the map only
// changes that element's CSS transform. The arrows are one SVG drawing in
// the same world.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { View, ViewEdge, ViewNode } from "./api";
import { markWords, type Mark } from "./changes";
import { count, kindName, layerIdOf, toneStyle } from "./words";

/** Pixels per unit of the layout the server computed. */
const UNIT = 100;
/** Size of one box in pixels (before zooming). */
const BOX_W = 200;
const BOX_H = 60;
/** How far an arrow stops short of a box, to leave room for its tip. */
const TIP = 11;
/** Distance between two rows of the layout, in pixels. */
const ROW = 1.6 * UNIT;
const MIN_ZOOM = 0.15;
/** The smallest zoom at which the names on the boxes can still be read. */
const READABLE_ZOOM = 0.62;
/** Empty space kept around the picture when it is fitted to the window. */
const MARGIN = 64;
const MAX_ZOOM = 2.5;

interface Point {
  x: number;
  y: number;
}

interface Props {
  view: View;
  selected: string | null;
  /** Set while changes are shown: the boxes that hold changed code. */
  marks: Map<string, Mark> | null;
  onSelect: (id: string | null) => void;
  onOpen: (viewId: string) => void;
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

/** The two lines of text on a box. */
function boxText(node: ViewNode): [string, string] {
  if (node.kind === "layer" || node.kind === "folder") {
    return [node.label, count(node.weight, "file")];
  }
  if (node.kind === "function" || node.kind === "class") {
    return [node.label, kindName(node.kind, node.subkind).toLowerCase()];
  }
  // A file's label can be a whole path. Show the name big, the folder small.
  const cut = node.label.lastIndexOf("/");
  if (cut < 0) return [node.label, kindName(node.kind, node.subkind)];
  const folders = node.label.slice(0, cut).split("/");
  const tail = folders.slice(-2).join("/");
  return [node.label.slice(cut + 1), folders.length > 2 ? `…/${tail}` : tail];
}

/** The curve of one arrow, and the point where its number is written. */
function route(from: Point, to: Point): { d: string; mid: Point } {
  const half = BOX_H / 2;
  const lean = (a: number, b: number) => clamp((b - a) * 0.12, -BOX_W / 2 + 24, BOX_W / 2 - 24);
  const down = to.y - from.y;

  if (Math.abs(down) > ROW * 1.5 && Math.abs(to.x - from.x) < BOX_W) {
    // The two boxes are in (nearly) the same column with other rows in
    // between. A straight arrow would run through the boxes in those rows,
    // so this one leaves from the side and bows around them.
    const side = Math.abs(to.x - from.x) > 1 ? Math.sign(to.x - from.x) : down > 0 ? 1 : -1;
    const nudge = down > 0 ? 9 : -9;
    const sx = from.x + side * (BOX_W / 2);
    const ex = to.x + side * (BOX_W / 2 + TIP);
    const sy = from.y + nudge;
    const ey = to.y - nudge;
    const outer = side > 0 ? Math.max(sx, ex) : Math.min(sx, ex);
    const cx = outer + side * (44 + (Math.abs(down) / ROW) * 22);
    return {
      d: `M${sx},${sy} C${cx},${sy} ${cx},${ey} ${ex},${ey}`,
      mid: { x: outer + side * (33 + (Math.abs(down) / ROW) * 16), y: (sy + ey) / 2 },
    };
  }

  if (Math.abs(down) > BOX_H) {
    // Different rows: leave one box at its bottom (or top) and arrive at
    // the facing side of the other. Arrows going up are shifted a little,
    // so that A -> B and B -> A do not lie on top of each other.
    const sign = down > 0 ? 1 : -1;
    const shift = sign > 0 ? -8 : 8;
    const sx = from.x + lean(from.x, to.x) + shift;
    const ex = to.x + lean(to.x, from.x) + shift;
    const sy = from.y + sign * half;
    const ey = to.y - sign * (half + TIP);
    const bend = (ey - sy) / 2;
    return {
      d: `M${sx},${sy} C${sx},${sy + bend} ${ex},${ey - bend} ${ex},${ey}`,
      mid: { x: (sx + ex) / 2, y: (sy + ey) / 2 },
    };
  }

  // Same row: arc over the top of the boxes.
  const side = to.x > from.x ? 1 : -1;
  const sx = from.x + side * (BOX_W / 4);
  const ex = to.x - side * (BOX_W / 4);
  const sy = from.y - half;
  const ey = to.y - half - TIP;
  const lift = Math.min(74, 34 + Math.abs(ex - sx) * 0.07);
  return {
    d: `M${sx},${sy} C${sx},${sy - lift} ${ex},${ey - lift} ${ex},${ey}`,
    mid: { x: (sx + ex) / 2, y: Math.min(sy, ey) - lift * 0.75 },
  };
}

function strokeWidth(edge: ViewEdge): number {
  return 1.4 + Math.min(4, Math.log2(edge.count)) * 0.55;
}

export function MapView({ view, selected, marks, onSelect, onOpen, tools }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const world = useRef<HTMLDivElement>(null);
  /** Where the map is: zoom `k` and offset `x`, `y` in screen pixels. */
  const camera = useRef({ k: 1, x: 0, y: 0 });
  const drag = useRef<{ pointer: number; startX: number; startY: number; fromX: number; fromY: number; moved: boolean } | null>(null);
  /** Set for a moment after a drag, so that the drag is not also a click. */
  const skipClick = useRef(false);
  const [hover, setHover] = useState<string | null>(null);

  const viewLayer = layerIdOf(view.breadcrumb[1]?.id);

  // Pixel position of every box, and the rectangle around all of them.
  const placed = useMemo(() => {
    const at = new Map<string, Point>();
    let left = Infinity;
    let right = -Infinity;
    let top = Infinity;
    let bottom = -Infinity;
    for (const node of view.nodes) {
      const point = { x: node.x * UNIT, y: node.y * UNIT };
      at.set(node.id, point);
      left = Math.min(left, point.x);
      right = Math.max(right, point.x);
      top = Math.min(top, point.y);
      bottom = Math.max(bottom, point.y);
    }
    const bounds = { x: left - BOX_W / 2, y: top - BOX_H / 2, w: right - left + BOX_W, h: bottom - top + BOX_H };
    // Keyboard order: left to right, top to bottom.
    const ordered = [...view.nodes].sort((a, b) => a.y - b.y || a.x - b.x);
    return { at, bounds, ordered };
  }, [view]);

  const apply = useCallback(() => {
    const { k, x, y } = camera.current;
    if (world.current) world.current.style.transform = `translate(${x}px, ${y}px) scale(${k})`;
  }, []);

  /** Zoom and move so that every box is visible, however small that makes them. */
  const showAll = useCallback(() => {
    const element = viewport.current;
    if (!element || view.nodes.length === 0) return;
    const { bounds } = placed;
    const k = clamp(
      Math.min((element.clientWidth - MARGIN * 2) / bounds.w, (element.clientHeight - MARGIN * 2) / bounds.h),
      MIN_ZOOM,
      1.1,
    );
    camera.current = {
      k,
      x: (element.clientWidth - bounds.w * k) / 2 - bounds.x * k,
      y: (element.clientHeight - bounds.h * k) / 2 - bounds.y * k,
    };
    apply();
  }, [placed, view.nodes.length, apply]);

  // Where the map starts when a view opens. Small views are shown whole.
  // Big views start at a zoom where the names can be read, at the top of
  // the picture (or on the selected box), and the user moves from there.
  const selectedOnArrival = useRef(selected);
  selectedOnArrival.current = selected;
  useLayoutEffect(() => {
    showAll();
    const element = viewport.current;
    if (!element || camera.current.k >= READABLE_ZOOM) return;
    const { bounds, at } = placed;
    const k = READABLE_ZOOM;
    const focus = selectedOnArrival.current ? at.get(selectedOnArrival.current) : undefined;
    camera.current = focus
      ? { k, x: element.clientWidth / 2 - focus.x * k, y: element.clientHeight / 2 - focus.y * k }
      : { k, x: (element.clientWidth - bounds.w * k) / 2 - bounds.x * k, y: MARGIN - bounds.y * k };
    apply();
  }, [showAll, placed, apply]);

  /** Zoom by `factor`, keeping the point under (px, py) where it is. */
  const zoomAt = useCallback(
    (px: number, py: number, factor: number) => {
      const now = camera.current;
      const k = clamp(now.k * factor, MIN_ZOOM, MAX_ZOOM);
      const ratio = k / now.k;
      camera.current = { k, x: px - (px - now.x) * ratio, y: py - (py - now.y) * ratio };
      apply();
    },
    [apply],
  );

  useEffect(() => {
    tools.current = {
      zoom: (factor) => {
        const element = viewport.current;
        if (element) zoomAt(element.clientWidth / 2, element.clientHeight / 2, factor);
      },
      fit: showAll,
    };
    return () => {
      tools.current = null;
    };
  }, [tools, zoomAt, showAll]);

  // The wheel listener is added by hand because it must be allowed to stop
  // the page from scrolling, which the normal `onWheel` is not.
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const box = element.getBoundingClientRect();
      // A pinch on a trackpad arrives as a wheel event with ctrlKey set.
      const speed = event.ctrlKey ? 0.01 : 0.0018;
      zoomAt(event.clientX - box.left, event.clientY - box.top, Math.exp(-event.deltaY * speed));
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [zoomAt]);

  // When a box that is off screen gets the keyboard focus, the browser
  // scrolls the viewport to show it. Turn that scroll into a move of the
  // map, so the camera stays the one thing that says where the map is.
  const onScroll = () => {
    const element = viewport.current;
    if (!element || (element.scrollLeft === 0 && element.scrollTop === 0)) return;
    const now = camera.current;
    camera.current = { ...now, x: now.x - element.scrollLeft, y: now.y - element.scrollTop };
    element.scrollLeft = 0;
    element.scrollTop = 0;
    apply();
  };

  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0) return;
    const { x, y } = camera.current;
    drag.current = { pointer: event.pointerId, startX: event.clientX, startY: event.clientY, fromX: x, fromY: y, moved: false };
  };

  const onPointerMove = (event: PointerEvent) => {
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
    }
    camera.current = { ...camera.current, x: current.fromX + dx, y: current.fromY + dy };
    apply();
  };

  const onPointerUp = (event: PointerEvent) => {
    const current = drag.current;
    if (!current || current.pointer !== event.pointerId) return;
    drag.current = null;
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
    else onSelect(node.id);
  };

  const clickBackground = (event: MouseEvent) => {
    if (skipClick.current) return;
    if ((event.target as HTMLElement).closest(".node")) return;
    onSelect(null);
  };

  // The box the user is pointing at (or has selected), and its neighbors.
  const active = hover ?? selected;
  const near = useMemo(() => {
    if (!active || !placed.at.has(active)) return null;
    const ids = new Set([active]);
    for (const edge of view.edges) {
      if (edge.src === active) ids.add(edge.dst);
      if (edge.dst === active) ids.add(edge.src);
    }
    return ids;
  }, [active, placed, view.edges]);

  const arrows = useMemo(() => {
    const drawn = [];
    for (const edge of view.edges) {
      const from = placed.at.get(edge.src);
      const to = placed.at.get(edge.dst);
      if (!from || !to || edge.src === edge.dst) continue;
      const touches = edge.src === active || edge.dst === active;
      drawn.push({ edge, ...route(from, to), state: !near ? "" : touches ? "-on" : "-off" });
    }
    // Highlighted arrows are drawn last, so they lie on top.
    return drawn.sort((a, b) => Number(a.state === "-on") - Number(b.state === "-on"));
  }, [view.edges, placed, active, near]);

  return (
    <div class="map">
      <div
        class="map-viewport"
        ref={viewport}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onClick={clickBackground}
        onScroll={onScroll}
      >
        <div class="world" ref={world}>
          {/* The key makes a fresh element per view, which replays the short arrival animation. */}
          <div class="world-inner" key={view.id}>
            <svg class="edges" aria-hidden="true">
              <defs>
                {["", "-on", "-off"].map((state) => (
                  <marker
                    id={`tip${state}`}
                    class={`tip tip${state}`}
                    viewBox="0 0 10 10"
                    refX="1"
                    refY="5"
                    markerWidth="13"
                    markerHeight="13"
                    markerUnits="userSpaceOnUse"
                    orient="auto"
                  >
                    <path d="M0,0.5 L9.5,5 L0,9.5 z" />
                  </marker>
                ))}
              </defs>
              {arrows.map(({ edge, d, state }) => (
                <path
                  key={`${edge.src}>${edge.dst}`}
                  class={`edge edge${state}${edge.inferred_only ? " edge-guess" : ""}`}
                  d={d}
                  stroke-width={strokeWidth(edge)}
                  marker-end={`url(#tip${state})`}
                />
              ))}
              {arrows.map(({ edge, mid, state }) =>
                state === "-on" && edge.count > 1 ? (
                  <text key={`n${edge.src}>${edge.dst}`} class="edge-count" x={mid.x} y={mid.y}>
                    {edge.count}
                  </text>
                ) : null,
              )}
            </svg>

            {placed.ordered.map((node) => {
              const point = placed.at.get(node.id)!;
              const [name, sub] = boxText(node);
              const layer = node.kind === "layer" ? layerIdOf(node.id) : viewLayer;
              const classes = ["node", `node-${node.kind}`];
              if (node.id === selected) classes.push("is-selected");
              if (near) classes.push(near.has(node.id) ? "is-near" : "is-far");
              const mark = marks?.get(node.id);
              const badge = mark ? markWords(mark, node.kind === "layer" || node.kind === "folder") : null;
              if (mark) classes.push(mark.changed ? "is-changed" : "is-affected");
              else if (marks && marks.size > 0) classes.push("is-plain");
              return (
                <button
                  key={node.id}
                  type="button"
                  class={classes.join(" ")}
                  style={`left:${point.x - BOX_W / 2}px;top:${point.y - BOX_H / 2}px;${toneStyle(layer)}`}
                  title={badge ? `${node.label} (${badge})` : node.label}
                  aria-pressed={node.id === selected}
                  onClick={() => clickNode(node)}
                  onPointerEnter={() => !drag.current?.moved && setHover(node.id)}
                  onPointerLeave={() => setHover(null)}
                >
                  <span class="node-dot" aria-hidden="true" />
                  <span class="node-name">{name}</span>
                  <span class="node-sub">{sub}</span>
                  {mark && <span class={`mark ${mark.changed ? "mark-changed" : "mark-affected"} node-mark`}>{badge}</span>}
                </button>
              );
            })}
          </div>
        </div>
        {view.nodes.length === 0 && <p class="map-empty">There is nothing inside this part of the project.</p>}
      </div>

    </div>
  );
}
