// "Ways In" Project Start Screen matching crates/app-gpui/src/views/welcome/ways_view.rs:
// 4 paths: Explain this project, See what changed, Change something (live /api/pack
// highlight on the 3D canvas), and Just the map.

import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export class WaysInView {
  constructor(el, { onExplain, onChanges, onDismiss, onPackHighlight, onOpenFile }) {
    this.el = el;
    this.onExplain = onExplain;
    this.onChanges = onChanges;
    this.onDismiss = onDismiss;
    this.onPackHighlight = onPackHighlight;
    this.onOpenFile = onOpenFile;
    this.debounceTimer = null;
  }

  show(projectName) {
    this.el.classList.remove("hidden");
    this.el.innerHTML = `
      <div style="display:flex;align-items:center;justify-content:space-between">
        <div>
          <div style="font-size:15px;font-weight:700">Where do you want to start in ${esc(projectName)}?</div>
          <div style="font-size:12.5px;color:var(--text-secondary);margin-top:2px">Choose a path or type what you want to change.</div>
        </div>
        <button class="quiet-pill" id="ways-close">✕</button>
      </div>

      <div class="ways-grid">
        <button class="way-card" id="way-explain">
          <strong>Explain this project</strong>
          <span>Group functions into features you can walk and light up.</span>
        </button>
        <button class="way-card" id="way-changes">
          <strong>See what changed</strong>
          <span>Inspect git diffs, affected callers, and test commands.</span>
        </button>
        <button class="way-card" id="way-story">
          <strong>Take the 6-step tour</strong>
          <span>Guided overview of how the codebase fits together.</span>
        </button>
        <button class="way-card" id="way-map">
          <strong>Just the map</strong>
          <span>Explore the 3D blocks, files, and request bridges directly.</span>
        </button>
      </div>

      <div style="display:flex;flex-direction:column;gap:8px">
        <input class="text-input" id="ways-pack-input" placeholder="Change something… e.g. login redirect or billing webhook" />
        <div id="ways-pack-results" style="display:flex;flex-direction:column;gap:6px;max-height:160px;overflow-y:auto"></div>
      </div>
    `;

    this.el.querySelector("#ways-close").onclick = () => {
      playSound("press");
      this.hide();
      this.onDismiss();
    };
    this.el.querySelector("#way-explain").onclick = () => {
      playSound("view");
      this.hide();
      this.onExplain();
    };
    this.el.querySelector("#way-changes").onclick = () => {
      playSound("view");
      this.hide();
      this.onChanges();
    };
    this.el.querySelector("#way-story").onclick = () => {
      playSound("view");
      this.hide();
      this.onDismiss("story");
    };
    this.el.querySelector("#way-map").onclick = () => {
      playSound("view");
      this.hide();
      this.onDismiss();
    };

    const input = this.el.querySelector("#ways-pack-input");
    const results = this.el.querySelector("#ways-pack-results");
    input.addEventListener("input", () => {
      clearTimeout(this.debounceTimer);
      const q = input.value.trim();
      if (!q) {
        results.innerHTML = "";
        this.onPackHighlight([]);
        return;
      }
      this.debounceTimer = setTimeout(async () => {
        try {
          const res = await fetch(`/api/pack?q=${encodeURIComponent(q)}`);
          if (!res.ok) return;
          const pack = await res.json();
          const files = pack.files || [];
          this.onPackHighlight(files.map((f) => f.path));
          if (files.length === 0) {
            results.innerHTML = `<div style="font-size:12px;color:var(--text-muted)">No matching files yet.</div>`;
            return;
          }
          results.innerHTML = files
            .slice(0, 6)
            .map(
              (f) => `
              <button class="menu-item" data-file="${esc(f.path)}">
                <span class="mono" style="font-size:12px">${esc(f.path)}</span>
                <span style="font-size:11px;color:var(--text-muted)">${esc((f.reasons || [])[0] || "")}</span>
              </button>`
            )
            .join("");
          for (const btn of results.querySelectorAll(".menu-item")) {
            btn.onclick = () => {
              playSound("select");
              this.onOpenFile(btn.dataset.file, 1);
            };
          }
        } catch (_) {}
      }, 180);
    });
  }

  hide() {
    this.el.classList.add("hidden");
  }
}
