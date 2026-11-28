// The map: boxes for the things in one view, arrows for what uses what.
//
// The boxes are ordinary HTML buttons (so text stays sharp and the keyboard
// works) placed inside one "world" element. Moving and zooming the map only
// changes that element's CSS transform. The arrows are one SVG drawing in
// the same world.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { View, ViewEdge, ViewNode } from "./api";
import { markWords, type Mark } from "./changes";
import { count } from "./words";

/** Height of one box in pixels (before zooming). */
const BOX_H = 34;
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
/** The smallest zoom at which the names on the boxes can still be read. */
const READABLE_ZOOM = 0.62;
/** Empty space kept around the picture when it is fitted to the window. */
const MARGIN = 64;
const MAX_ZOOM = 3;
/** How long the map takes to move to a new place by itself, in milliseconds. */
const GLIDE_MS = 160;
/** Zooming changes the level, like stepping closer to a thing or away from
    it. Zoomed in this far on a box that can be opened, the map goes inside
    it. Zoomed out until the whole view is this much smaller than the
    window, the map goes back to the view that holds this one. */
const ENTER_ZOOM = 2.4;
const LEAVE_BELOW = 0.6;
/** How long going inside a box or coming back out takes. */
const PASSAGE_MS = 280;
/** One turn of the wheel changes the level once. The next change needs a
    pause of this long first, so a long turn cannot fall through two levels. */
const WHEEL_PAUSE_MS = 200;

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
  /** Set while changes are shown: the boxes that hold changed code. */
  marks: Map<string, Mark> | null;
  /** Also draw the lines that a path of other lines already explains. */
  allLinks: boolean;
  onSelect: (id: string | null) => void;
  onOpen: (viewId: string) => void;
  /** The view that holds this one, if any. Zooming far out goes there. */
  parent: string | null;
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

/** What a box says: its name, and one small fact that differs per box. */
function boxText(node: ViewNode): { name: string; fact: string } {
  if (node.kind === "layer" || node.kind === "folder") {
    return { name: node.label, fact: count(node.weight, "file") };
  }
  const fact = node.used_by > 0 ? `used by ${node.used_by}` : "";
  // The name says what kind of thing it is: `name()` is a function.
  if (node.kind === "function") return { name: `${node.label}()`, fact };
  // A file's label can be a whole path. The box shows the name; the
  // whole path is in its tooltip and in the panel.
  return { name: node.label.slice(node.label.lastIndexOf("/") + 1), fact };
}

/** The width that fits the longest text of a view's boxes. */
function boxWidth(texts: Iterable<{ name: string; fact: string }>): number {
  let widest = 0;
  for (const { name, fact } of texts) {
    // About 7.3 pixels per letter of a name and 6.3 per letter of a fact.
    widest = Math.max(widest, name.length * 7.3 + (fact ? fact.length * 6.3 + 10 : 0));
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
  width: number;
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
function wire(view: View, at: Map<string, Point>, boxW: number): Wire[] {
  interface End {
    box: Point;
    /** The point the line goes to next from this box. */
    next: Point;
    slot: string;
    offset: number;
  }
  const half = BOX_H / 2;
  const drafts = [];
  const slots = new Map<string, End[]>();
  for (const edge of view.edges) {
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
    };
  });
}

export function MapView({ view, selected, marks, allLinks, onSelect, onOpen, parent, tools }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const world = useRef<HTMLDivElement>(null);
  const camera = useRef<Camera>({ k: 1, x: 0, y: 0 });
  /** While the map moves by itself: the running frame, and where it is going. */
  const motion = useRef<{ frame: number; to: Camera } | null>(null);
  const drag = useRef<{ pointer: number; startX: number; startY: number; fromX: number; fromY: number; moved: boolean } | null>(null);
  /** Set for a moment after a drag, so that the drag is not also a click. */
  const skipClick = useRef(false);
  const [hover, setHover] = useState<string | null>(null);
  /** The line the pointer is on. */
  const [hotLine, setHotLine] = useState<string | null>(null);
  /** After coming back out of a box: that box, marked for a moment. */
  const [cameFrom, setCameFrom] = useState<string | null>(null);
  /** True from a change of level by the wheel until the wheel pauses. */
  const wheelLocked = useRef(false);
  const lastWheel = useRef(0);

  // Pixel position of every box, and the rectangle around all of them.
  const placed = useMemo(() => {
    const texts = new Map(view.nodes.map((node) => [node.id, boxText(node)]));
    const boxW = boxWidth(texts.values());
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
    const bounds = { x: left, y: top - BOX_H / 2, w: right - left, h: bottom - top + BOX_H };
    // Keyboard order: left to right, top to bottom.
    const ordered = [...view.nodes].sort((a, b) => a.y - b.y || a.x - b.x);
    // A box that many others use stands out before any line is read.
    const most = Math.max(0, ...view.nodes.map((node) => node.used_by));
    const hubs = new Set(view.nodes.filter((node) => node.used_by >= 3 && node.used_by >= most * 0.6).map((node) => node.id));
    return { at, bounds, ordered, boxW, texts, hubs, wires: wire(view, at, boxW) };
  }, [view]);

  const apply = useCallback(() => {
    const { k, x, y } = camera.current;
    if (world.current) world.current.style.transform = `translate(${x}px, ${y}px) scale(${k})`;
  }, []);

  /** Stop a move that the map is making by itself. */
  const halt = useCallback(() => {
    if (motion.current) cancelAnimationFrame(motion.current.frame);
    motion.current = null;
  }, []);

  /** Move the map to `to` in a short, smooth move, so the eye can follow. */
  const glide = useCallback(
    (to: Camera, duration = GLIDE_MS) => {
      halt();
      const from = camera.current;
      if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
        camera.current = to;
        apply();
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
        motion.current = part < 1 ? { frame: requestAnimationFrame(step), to } : null;
      };
      motion.current = { frame: requestAnimationFrame(step), to };
    },
    [apply, halt],
  );

  /** The zoom and place at which every box is visible, however small that makes them. */
  const wholeView = useCallback((): Camera | null => {
    const element = viewport.current;
    if (!element || view.nodes.length === 0) return null;
    const { bounds } = placed;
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
  }, [placed, view.nodes.length]);

  // Where the map starts when a view opens. Small views are shown whole.
  // Big views start at a zoom where the names can be read, at the top of
  // the picture (or on the selected box), and the user moves from there.
  const selectedOnArrival = useRef(selected);
  selectedOnArrival.current = selected;
  /** The view that was shown before this one, with its picture. */
  const shown = useRef<{ view: View; placed: typeof placed } | null>(null);
  useLayoutEffect(() => {
    halt();
    const before = shown.current?.view.id === view.id ? null : shown.current;
    shown.current = { view, placed };
    const element = viewport.current;
    let to = wholeView();
    if (!element || !to) return;
    const { bounds, at } = placed;
    // The box this view was entered through, when the last view was the
    // one that holds this view. And the box the user came back out of,
    // when the last view was inside this one.
    const door = before?.view.nodes.find((node) => node.opens === view.id);
    const exit = before && !door ? view.nodes.find((node) => node.opens === before.view.id) : undefined;
    if (to.k < READABLE_ZOOM) {
      const k = READABLE_ZOOM;
      const focus = at.get(selectedOnArrival.current ?? "") ?? (exit && at.get(exit.id));
      to = focus
        ? { k, x: element.clientWidth / 2 - focus.x * k, y: element.clientHeight / 2 - focus.y * k }
        : { k, x: (element.clientWidth - bounds.w * k) / 2 - bounds.x * k, y: MARGIN - bounds.y * k };
    }
    const old = camera.current;
    if (before && door) {
      // Going inside: the new view starts as small as the box it was in,
      // at that box's place, and grows to its size.
      const from = before.placed.at.get(door.id)!;
      const k = clamp(Math.min((before.placed.boxW * old.k) / bounds.w, (BOX_H * old.k) / bounds.h), to.k * 0.12, to.k);
      camera.current = {
        k,
        x: from.x * old.k + old.x - (bounds.x + bounds.w / 2) * k,
        y: from.y * old.k + old.y - (bounds.y + bounds.h / 2) * k,
      };
      apply();
      glide(to, PASSAGE_MS);
    } else if (before && exit) {
      // Coming back out: the box starts as large as the view that was
      // inside it, and shrinks to its place among the others.
      const was = before.placed.bounds;
      const point = at.get(exit.id)!;
      const k = clamp(Math.min((was.w * old.k) / placed.boxW, (was.h * old.k) / BOX_H), to.k, 12);
      camera.current = {
        k,
        x: (was.x + was.w / 2) * old.k + old.x - point.x * k,
        y: (was.y + was.h / 2) * old.k + old.y - point.y * k,
      };
      apply();
      glide(to, PASSAGE_MS);
    } else {
      // Any other view arrives a little smaller and grows to its size.
      const small = 0.96;
      const midX = element.clientWidth / 2;
      const midY = element.clientHeight / 2;
      camera.current = { k: to.k * small, x: midX - (midX - to.x) * small, y: midY - (midY - to.y) * small };
      apply();
      glide(to);
    }
    setCameFrom(exit?.id ?? null);
    if (!exit) return;
    const timer = setTimeout(() => setCameFrom(null), 1600);
    return () => clearTimeout(timer);
  }, [wholeView, placed, apply, glide, halt]);

  // Selecting a box that is outside the window (from the search, the tour
  // or a list in the panel) brings it into the window.
  useEffect(() => {
    const element = viewport.current;
    const point = selected ? placed.at.get(selected) : undefined;
    if (!element || !point) return;
    const { k, x, y } = motion.current?.to ?? camera.current;
    const left = point.x * k + x;
    const top = point.y * k + y;
    const padX = (placed.boxW / 2) * k + 24;
    const padY = (BOX_H / 2) * k + 24;
    const inside =
      left - padX >= 0 && left + padX <= element.clientWidth && top - padY >= 0 && top + padY <= element.clientHeight;
    if (!inside) glide({ k, x: element.clientWidth / 2 - point.x * k, y: element.clientHeight / 2 - point.y * k });
  }, [selected, placed, glide]);

  /** The camera after zooming by `factor`, keeping the point under (px, py) where it is. */
  const zoomed = (from: Camera, px: number, py: number, factor: number, lowest = MIN_ZOOM): Camera => {
    const k = clamp(from.k * factor, lowest, MAX_ZOOM);
    const ratio = k / from.k;
    return { k, x: px - (px - from.x) * ratio, y: py - (py - from.y) * ratio };
  };

  useEffect(() => {
    tools.current = {
      zoom: (factor) => {
        const element = viewport.current;
        // A second press during the move adds to the first.
        const from = motion.current?.to ?? camera.current;
        if (element) glide(zoomed(from, element.clientWidth / 2, element.clientHeight / 2, factor));
      },
      fit: () => {
        const to = wholeView();
        if (to) glide(to);
      },
    };
    return () => {
      tools.current = null;
    };
  }, [tools, glide, wholeView]);

  // The wheel listener is added by hand because it must be allowed to stop
  // the page from scrolling, which the normal `onWheel` is not.
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const now = performance.now();
      const paused = now - lastWheel.current > WHEEL_PAUSE_MS;
      lastWheel.current = now;
      if (wheelLocked.current) {
        if (!paused) return;
        wheelLocked.current = false;
      }
      const box = element.getBoundingClientRect();
      const px = event.clientX - box.left;
      const py = event.clientY - box.top;
      // A pinch on a trackpad arrives as a wheel event with ctrlKey set.
      const speed = event.ctrlKey ? 0.01 : 0.0018;
      const factor = Math.exp(-event.deltaY * speed);
      halt();
      // Zooming out past the whole view goes back to the view around it.
      const leaveAt = (wholeView()?.k ?? MIN_ZOOM) * LEAVE_BELOW;
      if (parent && factor < 1 && camera.current.k * factor < leaveAt) {
        wheelLocked.current = true;
        onOpen(parent);
        return;
      }
      camera.current = zoomed(camera.current, px, py, factor, Math.min(MIN_ZOOM, leaveAt));
      apply();
      // Zooming far in on a box goes inside it.
      if (factor > 1 && camera.current.k >= ENTER_ZOOM) {
        const { k, x, y } = camera.current;
        const reachX = placed.boxW / 2 + 32 / k;
        const reachY = BOX_H / 2 + 32 / k;
        const under = view.nodes.find((node) => {
          const point = placed.at.get(node.id)!;
          return node.opens && Math.abs((px - x) / k - point.x) <= reachX && Math.abs((py - y) / k - point.y) <= reachY;
        });
        if (under?.opens) {
          wheelLocked.current = true;
          onOpen(under.opens);
        }
      }
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [apply, halt, wholeView, placed, view, parent, onOpen]);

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
    halt();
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
      setHotLine(null);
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

  // Which lines are drawn, and how. At rest: the lines that no path of
  // other lines explains, in gray. With a box pointed at or selected: all
  // of that box's lines, colored by direction, and the rest stepped back.
  const lines = useMemo(() => {
    const drawn = [];
    for (const one of placed.wires) {
      const { edge } = one;
      const touches = edge.src === active || edge.dst === active;
      const hot = one.key === hotLine;
      if (edge.implied && !allLinks && !touches && !hot) continue;
      // Seen from the active box: a line to something it uses, or a line
      // from something that uses it. A two-way line takes its stronger side.
      const state = !near ? "" : !touches ? "-off" : edge.src === active ? "-uses" : "-used";
      const tips = one.tips.map((tip) => ({
        d: tip.d,
        state: !near || !touches ? state : tip.at === active ? "-used" : "-uses",
      }));
      drawn.push({ ...one, state, tips, hot, order: Number(touches) + 2 * Number(hot) });
    }
    // Highlighted lines are drawn last, so they lie on top.
    return drawn.sort((a, b) => a.order - b.order);
  }, [placed, active, near, allLinks, hotLine]);
  const hot = lines.find((line) => line.hot);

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
              {lines.map(({ key, edge, d, tips, state, hot, width }) => (
                <g key={key} class={`edge edge${state}${hot ? " edge-hot" : ""}${edge.inferred_only ? " edge-guess" : ""}`}>
                  <path class="edge-line" d={d} stroke-width={width} />
                  {tips.map((tip) => (
                    <path class={`edge-tip edge-tip${tip.state}`} d={tip.d} />
                  ))}
                  {/* A wide invisible copy, so the line is easy to point at. */}
                  <path
                    class="edge-hit"
                    d={d}
                    onPointerEnter={() => !drag.current?.moved && setHotLine(key)}
                    onPointerLeave={() => setHotLine(null)}
                  />
                </g>
              ))}
              {hot && (
                <text class="edge-label" x={hot.mid.x} y={hot.mid.y - (hot.edge.back_count > 0 ? 8 : 0)}>
                  <tspan x={hot.mid.x}>
                    {placed.texts.get(hot.edge.src)?.name} uses {placed.texts.get(hot.edge.dst)?.name} {count(hot.edge.count, "time")}
                  </tspan>
                  {hot.edge.back_count > 0 && (
                    <tspan x={hot.mid.x} dy="16">
                      {placed.texts.get(hot.edge.dst)?.name} uses {placed.texts.get(hot.edge.src)?.name} {count(hot.edge.back_count, "time")}
                    </tspan>
                  )}
                </text>
              )}
            </svg>

            {placed.ordered.map((node) => {
              const point = placed.at.get(node.id)!;
              const { name, fact } = placed.texts.get(node.id)!;
              const classes = ["node"];
              if (placed.hubs.has(node.id)) classes.push("is-hub");
              if (node.id === selected) classes.push("is-selected");
              if (node.id === cameFrom) classes.push("is-from");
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
                  style={`left:${point.x - placed.boxW / 2}px;top:${point.y - BOX_H / 2}px;width:${placed.boxW}px`}
                  title={(badge ? `${node.label} (${badge})` : node.label) + (node.opens ? "\nClick again, or zoom in, to look inside" : "")}
                  aria-pressed={node.id === selected}
                  onClick={() => clickNode(node)}
                  onPointerEnter={() => !drag.current?.moved && setHover(node.id)}
                  onPointerLeave={() => setHover(null)}
                >
                  <span class="node-name">{name}</span>
                  {fact && <span class="node-fact">{fact}</span>}
                  {/* Shown while the box is pointed at or selected: it can be opened. */}
                  <svg class="node-open" viewBox="0 0 12 12" aria-hidden="true">
                    {node.opens && <path d="M4.5 2.5 8 6l-3.5 3.5" />}
                  </svg>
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
