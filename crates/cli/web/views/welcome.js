// Welcome Home Screen matching crates/app-gpui/src/views/welcome.rs:
// Brand wordmark, tagline, glass action button, flat recent project rows,
// and interactive 3D Stack preview with gentle rotation.

import { paintSceneFrame } from "/web/canvas/painter.js";
import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function shortPath(p) {
  return String(p ?? "").replace(/^\/(?:Users|home)\/[^/]+/, "~");
}

function relativeTime(ts) {
  if (!ts) return "";
  const secs = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (secs < 60) return "just now";
  if (secs < 3600) return `${Math.floor(secs / 60)}m ago`;
  if (secs < 86400) return `${Math.floor(secs / 3600)}h ago`;
  const days = Math.floor(secs / 86400);
  return days === 1 ? "1 day ago" : `${days} days ago`;
}

export class WelcomeView {
  constructor(rootEl, { getSystemMode, onOpenProject, onPickFolder }) {
    this.rootEl = rootEl;
    this.getSystemMode = getSystemMode;
    this.onOpenProject = onOpenProject;
    this.onPickFolder = onPickFolder;
    this.turn = 32;
    this.tilt = 27;
    this.dragging = false;
    this.lastX = 0;
    this.lastY = 0;
    this._spinRaf = 0;
    this._spinLastTs = 0;
    this._renderPending = false;
  }

  async render() {
    const listEl = this.rootEl.querySelector("#welcome-recent-list");
    const canvas = this.rootEl.querySelector("#welcome-stack-canvas");
    const openBtn = this.rootEl.querySelector("#welcome-open-folder");

    if (openBtn && !openBtn._bound) {
      openBtn._bound = true;
      openBtn.addEventListener("click", () => {
        playSound("press");
        this.onPickFolder();
      });
    }

    if (canvas && !canvas._bound) {
      canvas._bound = true;
      canvas.addEventListener("pointerdown", (e) => {
        this.dragging = true;
        this.lastX = e.clientX;
        this.lastY = e.clientY;
        canvas.setPointerCapture(e.pointerId);
      });
      canvas.addEventListener("pointermove", (e) => {
        if (!this.dragging) return;
        this.turn = (this.turn + (e.clientX - this.lastX) * 0.5) % 360;
        this.tilt = Math.max(15, Math.min(78, this.tilt + (e.clientY - this.lastY) * 0.35));
        this.lastX = e.clientX;
        this.lastY = e.clientY;
        this.renderStack(canvas);
      });
      canvas.addEventListener("pointerup", () => {
        this.dragging = false;
        this._spinLastTs = performance.now();
      });
    }

    await Promise.all([this.loadRecent(listEl), this.renderStack(canvas)]);
    this.startSpin(canvas);
  }

  startSpin(canvas) {
    this.stopSpin();
    if (!canvas) return;
    this._spinLastTs = performance.now();
    const tick = (now) => {
      if (!this._spinRaf) return;
      const dt = Math.min(0.1, Math.max(0, (now - this._spinLastTs) / 1000));
      this._spinLastTs = now;
      const lessMotion = document.documentElement.classList.contains("less-motion");
      const hidden = this.rootEl.classList.contains("hidden");
      if (!this.dragging && !lessMotion && !hidden && !this._renderPending && dt > 0) {
        this.turn = (this.turn + 7 * dt) % 360;
        this._renderPending = true;
        this.renderStack(canvas).finally(() => {
          this._renderPending = false;
        });
      }
      if (this._spinRaf) {
        this._spinRaf = requestAnimationFrame(tick);
      }
    };
    this._spinRaf = requestAnimationFrame(tick);
  }

  stopSpin() {
    if (this._spinRaf) {
      cancelAnimationFrame(this._spinRaf);
      this._spinRaf = 0;
    }
  }

  async loadRecent(listEl) {
    if (!listEl) return;
    try {
      const res = await fetch("/api/projects");
      if (!res.ok) return;
      const data = await res.json();
      const recent = data.recent || [];
      if (recent.length === 0) {
        listEl.innerHTML = `<div class="recent-row"><div class="recent-row-inner"><span class="recent-ago">No recent projects yet — open any folder to map it.</span></div></div>`;
        return;
      }
      listEl.innerHTML = recent
        .map((p) => {
          const time = relativeTime(p.openedAt);
          const ago =
            p.explainProgress === "saved"
              ? time ? `explained, ${time}` : "explained"
              : time;
          return `
            <button class="recent-row" data-path="${esc(p.path)}">
              <div class="recent-row-inner">
                <div class="recent-row-top">
                  <div class="recent-row-left">
                    <span class="recent-name">${esc(p.name)}</span>
                    <span class="recent-path">${esc(shortPath(p.path))}</span>
                  </div>
                  ${ago ? `<span class="recent-ago">${esc(ago)}</span>` : ""}
                </div>
                ${p.summary ? `<div class="recent-summary">${esc(p.summary)}</div>` : ""}
              </div>
            </button>
          `;
        })
        .join("");

      for (const btn of listEl.querySelectorAll(".recent-row[data-path]")) {
        btn.addEventListener("click", () => {
          playSound("select");
          this.onOpenProject(btn.dataset.path);
        });
      }
    } catch (_) {}
  }

  async renderStack(canvas) {
    if (!canvas) return;
    const w = Math.max(280, canvas.clientWidth || 520);
    const h = Math.max(280, canvas.clientHeight || 420);
    try {
      const res = await fetch(
        `/api/welcome/stack/frame?w=${w}&h=${h}&turn=${this.turn.toFixed(1)}&tilt=${this.tilt.toFixed(1)}&system=${encodeURIComponent(this.getSystemMode())}`
      );
      if (!res.ok) return;
      const data = await res.json();
      if (data.frame) paintSceneFrame(canvas, data.frame);
    } catch (_) {}
  }
}
