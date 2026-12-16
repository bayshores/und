// HTML5 2D <canvas> DrawOp painter matching crates/app-gpui/src/canvas/parts_paint.rs.
// Renders every und-scene DrawOp variant with HiDPI scaling, B612 + JetBrains Mono,
// dotted drafting background, and smooth 60fps pointer/orbit/pan/zoom interaction.

const imageCache = new Map();

function getCachedImage(url, onLoad) {
  let entry = imageCache.get(url);
  if (!entry) {
    const img = new Image();
    entry = { img, loaded: false };
    img.onload = () => {
      entry.loaded = true;
      onLoad();
    };
    img.src = url;
    imageCache.set(url, entry);
  }
  return entry;
}

function drawRoundedRectPath(ctx, x, y, w, h, r) {
  const rad = Math.min(r, w * 0.5, h * 0.5);
  ctx.beginPath();
  ctx.moveTo(x + rad, y);
  ctx.arcTo(x + w, y, x + w, y + h, rad);
  ctx.arcTo(x + w, y + h, x, y + h, rad);
  ctx.arcTo(x, y + h, x, y, rad);
  ctx.arcTo(x, y, x + w, y, rad);
  ctx.closePath();
}

export function paintSceneFrame(canvas, frame, onImageLoaded = () => {}) {
  if (!canvas || !frame) return;
  const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
  const w = Math.max(1, canvas.clientWidth || frame.width);
  const h = Math.max(1, canvas.clientHeight || frame.height);
  const targetW = Math.round(w * dpr);
  const targetH = Math.round(h * dpr);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
  }

  const ctx = canvas.getContext("2d");
  ctx.save();
  ctx.scale(dpr, dpr);

  // 1. Drafting canvas background + subtle dot grid
  ctx.fillStyle = frame.bg || "#111318";
  ctx.fillRect(0, 0, w, h);

  if (frame.dot) {
    ctx.fillStyle = frame.dot;
    const step = 28;
    for (let y = 14; y < h; y += step) {
      for (let x = 14; x < w; x += step) {
        ctx.fillRect(x, y, 1.5, 1.5);
      }
    }
  }

  // 2. Replay every DrawOp in exact painter order
  for (const op of frame.ops || []) {
    switch (op.op) {
      case "polygon": {
        const pts = op.points;
        if (!pts || pts.length < 3) break;
        ctx.beginPath();
        ctx.moveTo(pts[0].x, pts[0].y);
        for (let i = 1; i < pts.length; i++) {
          ctx.lineTo(pts[i].x, pts[i].y);
        }
        ctx.closePath();
        ctx.fillStyle = op.fill;
        ctx.fill();
        if (op.edge) {
          ctx.strokeStyle = op.edge;
          ctx.lineWidth = 1;
          ctx.stroke();
        }
        break;
      }
      case "line": {
        ctx.beginPath();
        ctx.moveTo(op.from.x, op.from.y);
        ctx.lineTo(op.to.x, op.to.y);
        ctx.strokeStyle = op.color;
        ctx.lineWidth = op.width || 1;
        ctx.lineCap = "round";
        ctx.stroke();
        break;
      }
      case "ring": {
        const pts = op.points;
        if (!pts || pts.length < 2) break;
        ctx.beginPath();
        ctx.moveTo(pts[0].x, pts[0].y);
        for (let i = 1; i < pts.length; i++) {
          ctx.lineTo(pts[i].x, pts[i].y);
        }
        ctx.closePath();
        ctx.strokeStyle = op.color;
        ctx.lineWidth = op.width || 2;
        ctx.lineJoin = "round";
        ctx.stroke();
        break;
      }
      case "ellipse": {
        ctx.beginPath();
        ctx.ellipse(op.center.x, op.center.y, op.rx, op.ry, 0, 0, Math.PI * 2);
        ctx.fillStyle = op.color;
        ctx.fill();
        break;
      }
      case "rect": {
        const b = op.bounds;
        drawRoundedRectPath(ctx, b.origin.x, b.origin.y, b.size.width, b.size.height, op.radius || 0);
        ctx.fillStyle = op.fill;
        ctx.fill();
        if (op.border) {
          ctx.strokeStyle = op.border;
          ctx.lineWidth = 1;
          ctx.stroke();
        }
        break;
      }
      case "text": {
        const family = op.mono ? '"JetBrains Mono", monospace' : '"B612", sans-serif';
        ctx.font = `${op.weight || 400} ${op.size || 12}px ${family}`;
        ctx.textBaseline = "top";
        ctx.textAlign = op.align_center ? "center" : "left";
        if (op.halo) {
          ctx.strokeStyle = op.halo;
          ctx.lineWidth = 3.2;
          ctx.lineJoin = "round";
          ctx.strokeText(op.text, op.at.x, op.at.y);
        }
        ctx.fillStyle = op.color;
        ctx.fillText(op.text, op.at.x, op.at.y);
        break;
      }
      case "styled_line": {
        const family = op.mono ? '"JetBrains Mono", monospace' : '"B612", sans-serif';
        const baseWeight = op.weight || 400;
        const size = op.size || 12;
        ctx.textBaseline = "top";
        ctx.textAlign = "left";
        const runs = op.runs || [];
        const boldRuns = op.bold_runs || [];
        let x = op.at.x;
        if (op.align_center) {
          let totalW = 0;
          let off = 0;
          for (let i = 0; i < runs.length; i++) {
            const [len] = runs[i];
            const w = boldRuns[i] ? 700 : baseWeight;
            ctx.font = `${w} ${size}px ${family}`;
            totalW += ctx.measureText(op.text.slice(off, off + len)).width;
            off += len;
          }
          x -= totalW * 0.5;
        }
        let offset = 0;
        for (let i = 0; i < runs.length; i++) {
          const [len, color] = runs[i];
          const w = boldRuns[i] ? 700 : baseWeight;
          ctx.font = `${w} ${size}px ${family}`;
          const slice = op.text.slice(offset, offset + len);
          ctx.fillStyle = color;
          ctx.fillText(slice, x, op.at.y);
          x += ctx.measureText(slice).width;
          offset += len;
        }
        break;
      }
      case "image": {
        const b = op.bounds;
        const entry = getCachedImage(op.url, onImageLoaded);
        if (entry.loaded) {
          ctx.save();
          ctx.globalAlpha = op.alpha ?? 1;
          drawRoundedRectPath(ctx, b.origin.x, b.origin.y, b.size.width, b.size.height, op.radius || 4);
          ctx.clip();
          ctx.drawImage(entry.img, b.origin.x, b.origin.y, b.size.width, b.size.height);
          ctx.restore();
        }
        break;
      }
    }
  }

  ctx.restore();

  // Apply cursor hint
  const cursorMap = {
    default: "default",
    pointer: "pointer",
    grab: "grab",
    grabbing: "grabbing",
  };
  canvas.style.cursor = cursorMap[frame.cursor] || "default";
}

/**
 * Attaches interactive 60fps orbit, pan, wheel zoom, hover, and click handling
 * to the main 3D scene canvas backed by `/api/scene/frame` & `/api/scene/input`.
 */
export class SceneCanvasController {
  constructor(canvas, { getSystemMode, onHitClick, onFrame }) {
    this.canvas = canvas;
    this.getSystemMode = getSystemMode;
    this.onHitClick = onHitClick;
    this.onFrame = onFrame;
    this.lastFrame = null;
    this.dragging = false;
    this.dragMoved = false;
    this.dragButton = 0;
    this.lastX = 0;
    this.lastY = 0;
    this.t0 = performance.now();
    this.inFlight = false;
    this.animRaf = null;
    this.pulseActive = false;

    this._bindEvents();
  }

  _reduceMotion() {
    return (
      document.documentElement.classList.contains("less-motion") ||
      (window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches)
    );
  }

  _qs() {
    const rm = this._reduceMotion() ? 1 : 0;
    return `system=${encodeURIComponent(this.getSystemMode())}&reduce_motion=${rm}`;
  }

  resetClock() {
    this.t0 = performance.now();
  }

  _dims() {
    return {
      width: Math.max(200, this.canvas.clientWidth || window.innerWidth),
      height: Math.max(200, this.canvas.clientHeight || window.innerHeight - 52),
      t: (performance.now() - this.t0) / 1000,
    };
  }

  async refresh() {
    if (this.refreshInFlight) return;
    this.refreshInFlight = true;
    const { width, height, t } = this._dims();
    try {
      const res = await fetch(`/api/scene/frame?w=${width}&h=${height}&t=${t.toFixed(3)}&${this._qs()}`);
      if (!res.ok) return;
      const data = await res.json();
      this._applyFrame(data.frame);
    } catch (_) {
    } finally {
      this.refreshInFlight = false;
    }
  }

  async sendInput(payload) {
    const { width, height, t } = this._dims();
    const reduce_motion = this._reduceMotion();
    try {
      const res = await fetch(`/api/scene/input?${this._qs()}`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ width, height, t, reduce_motion, ...payload }),
      });
      if (!res.ok) return null;
      const data = await res.json();
      if (data.frame) this._applyFrame(data.frame);
      if (data.clicked && this.onHitClick) {
        this.onHitClick(data.clicked);
      }
      return data;
    } catch (_) {
      return null;
    }
  }

  _applyFrame(frame) {
    this.lastFrame = frame;
    paintSceneFrame(this.canvas, frame, () => {
      if (this.lastFrame) paintSceneFrame(this.canvas, this.lastFrame);
    });
    if (this.onFrame) this.onFrame(frame);
  }

  startPulse() {
    if (this.pulseActive) return;
    this.pulseActive = true;
    const tick = () => {
      if (!this.pulseActive) return;
      if (
        !this.dragging &&
        !this.inFlight &&
        !document.hidden &&
        !this._reduceMotion() &&
        this.lastFrame &&
        this.lastFrame.needs_anim_frame
      ) {
        this.refresh();
      }
      this.animRaf = requestAnimationFrame(tick);
    };
    this.animRaf = requestAnimationFrame(tick);
  }

  stopPulse() {
    this.pulseActive = false;
    if (this.animRaf) {
      cancelAnimationFrame(this.animRaf);
      this.animRaf = null;
    }
  }

  _bindEvents() {
    this.canvas.addEventListener("pointerdown", (e) => {
      this.dragging = true;
      this.dragMoved = false;
      this.dragButton = e.button;
      this.lastX = e.clientX;
      this.lastY = e.clientY;
      this.canvas.setPointerCapture(e.pointerId);
      const rect = this.canvas.getBoundingClientRect();
      this.sendInput({ kind: "pointer_down", x: e.clientX - rect.left, y: e.clientY - rect.top });
    });

    this.canvas.addEventListener("pointermove", (e) => {
      const rect = this.canvas.getBoundingClientRect();
      const x = e.clientX - rect.left;
      const y = e.clientY - rect.top;

      if (this.dragging) {
        const dx = e.clientX - this.lastX;
        const dy = e.clientY - this.lastY;
        if (Math.abs(dx) + Math.abs(dy) > 2) this.dragMoved = true;
        this.lastX = e.clientX;
        this.lastY = e.clientY;
        if (this.inFlight) return;
        this.inFlight = true;
        const kind = e.shiftKey || this.dragButton === 2 || e.altKey ? "orbit" : "pan";
        this.sendInput({ kind, dx, dy, dragging: true }).finally(() => {
          this.inFlight = false;
        });
      } else {
        if (this.inFlight) return;
        this.inFlight = true;
        this.sendInput({ kind: "pointer_move", x, y }).finally(() => {
          this.inFlight = false;
        });
      }
    });

    this.canvas.addEventListener("pointerup", (e) => {
      if (!this.dragging) return;
      this.dragging = false;
      const rect = this.canvas.getBoundingClientRect();
      const x = e.clientX - rect.left;
      const y = e.clientY - rect.top;
      if (!this.dragMoved) {
        this.sendInput({ kind: "pointer_up", x, y });
      } else {
        this.sendInput({ kind: "pan", dx: 0, dy: 0, dragging: false });
      }
    });

    this.canvas.addEventListener("contextmenu", (e) => e.preventDefault());

    this.canvas.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        const rect = this.canvas.getBoundingClientRect();
        const factor = e.deltaY < 0 ? 1.12 : 0.89;
        this.sendInput({
          kind: "wheel",
          factor,
          x: e.clientX - rect.left,
          y: e.clientY - rect.top,
        });
      },
      { passive: false }
    );

    window.addEventListener("resize", () => this.refresh());
  }
}
