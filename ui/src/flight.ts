// How the map travels by itself from one place to another: it zooms out
// while it travels and zooms back in as it arrives, so the eye can follow
// the whole way. This is the path of "Smooth and efficient zooming and
// panning" by van Wijk and Nuij (2003), the same one d3 uses.

/** Where the map is: zoom `k` and offset `x`, `y` in screen pixels. */
export interface Camera {
  k: number;
  x: number;
  y: number;
}

export interface Path {
  /** The camera at `part` of the way, from 0 to 1. */
  at: (part: number) => Camera;
  /** How long the way feels, in seconds at the path's own speed. */
  seconds: number;
  /** The part of the way at which the map is zoomed out the most. */
  widest: number;
}

/** The path from `from` to `to` in a window `width` by `height` pixels.
    A larger `rho` zooms out farther on the way. */
export function zoomPath(from: Camera, to: Camera, width: number, height: number, rho = Math.SQRT2): Path {
  const rho2 = rho * rho;
  const rho4 = rho2 * rho2;
  // The world point in the middle of the window, and how wide the window is in the world.
  const x0 = (width / 2 - from.x) / from.k;
  const y0 = (height / 2 - from.y) / from.k;
  const w0 = width / from.k;
  const x1 = (width / 2 - to.x) / to.k;
  const y1 = (height / 2 - to.y) / to.k;
  const w1 = width / to.k;
  const dx = x1 - x0;
  const dy = y1 - y0;
  const d2 = dx * dx + dy * dy;
  const camera = (x: number, y: number, w: number): Camera => {
    const k = width / w;
    return { k, x: width / 2 - x * k, y: height / 2 - y * k };
  };

  // The same middle: only the zoom changes.
  if (d2 < 1e-9) {
    const s = Math.log(w1 / w0) / rho;
    return {
      at: (part) => camera(x0 + part * dx, y0 + part * dy, w0 * Math.exp(rho * part * s)),
      seconds: (Math.abs(s) * rho) / Math.SQRT2,
      widest: from.k <= to.k ? 0 : 1,
    };
  }

  const d1 = Math.sqrt(d2);
  const b0 = (w1 * w1 - w0 * w0 + rho4 * d2) / (2 * w0 * rho2 * d1);
  const b1 = (w1 * w1 - w0 * w0 - rho4 * d2) / (2 * w1 * rho2 * d1);
  const r0 = -Math.asinh(b0);
  const r1 = -Math.asinh(b1);
  const s = (r1 - r0) / rho;
  const at = (part: number) => {
    const r = rho * part * s + r0;
    const u = (w0 / (rho2 * d1)) * (Math.cosh(r0) * Math.tanh(r) - Math.sinh(r0));
    return camera(x0 + u * dx, y0 + u * dy, (w0 * Math.cosh(r0)) / Math.cosh(r));
  };
  // The window is widest where `rho * part * s + r0` is 0.
  const turn = -r0 / (rho * s);
  return {
    at,
    seconds: (s * rho) / Math.SQRT2,
    widest: turn > 0 && turn < 1 ? turn : from.k <= to.k ? 0 : 1,
  };
}

/** A path that zooms out at least to the zoom `most` on the way. */
export function pathThrough(from: Camera, to: Camera, width: number, height: number, most: number): Path {
  const lowest = (rho: number) => {
    const path = zoomPath(from, to, width, height, rho);
    return path.at(path.widest).k;
  };
  if (lowest(Math.SQRT2) <= most) return zoomPath(from, to, width, height);
  let low = Math.SQRT2;
  let high = 2;
  while (lowest(high) > most && high < 64) high *= 2;
  for (let i = 0; i < 24; i++) {
    const middle = (low + high) / 2;
    if (lowest(middle) > most) low = middle;
    else high = middle;
  }
  return zoomPath(from, to, width, height, high);
}

/** Slow at both ends, and not much faster in the middle, so what the map
    passes on the way can be seen. */
export function easeInOut(part: number): number {
  return (1 - Math.cos(Math.PI * part)) / 2;
}
