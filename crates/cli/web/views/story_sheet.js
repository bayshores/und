// Story Tab Side Sheet matching crates/app-gpui/src/views/story_sheet.rs:
// 6-step guided tour (/api/story) synced to TabFocus::Story on the 3D canvas
// plus spoken-ready summary card with Copy button.

import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export class StorySheet {
  constructor(sheetEl, { onFocusFiles, onOpenFile, onClose }) {
    this.sheetEl = sheetEl;
    this.onFocusFiles = onFocusFiles;
    this.onOpenFile = onOpenFile;
    this.onClose = onClose;
    this.tour = null;
    this.step = 0;
  }

  async open() {
    this.sheetEl.classList.remove("hidden");
    this.sheetEl.innerHTML = `<div class="sheet-header"><span class="sheet-title">Story</span><button class="quiet-pill" id="sheet-close">✕</button></div><div class="sheet-body">Building 6-step tour…</div>`;
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();

    const res = await fetch("/api/story");
    if (!res.ok) return;
    this.tour = await res.json();
    this.step = 0;
    this.render();
  }

  next() {
    if (!this.tour) return;
    const max = (this.tour.steps || []).length;
    if (this.step < max) {
      this.step++;
      playSound("walk_step");
      this.render();
    }
  }

  back() {
    if (!this.tour) return;
    if (this.step > 0) {
      this.step--;
      playSound("walk_step");
      this.render();
    }
  }

  render() {
    const steps = this.tour?.steps || [];
    const isSummary = this.step >= steps.length;

    if (isSummary) {
      this.onFocusFiles([]);
      this.sheetEl.innerHTML = `
        <div class="sheet-header">
          <span class="sheet-title">Story · Ready to explain</span>
          <button class="quiet-pill" id="sheet-close">✕</button>
        </div>
        <div class="sheet-body">
          <div style="font-size:12px;color:var(--accent-success);font-weight:700;text-transform:uppercase;letter-spacing:0.05em">Say it out loud</div>
          <div class="glass-card" style="padding:14px;font-size:14px;line-height:1.6">${esc(this.tour.explain || "")}</div>
          <button class="main-pill" id="story-copy">Copy summary</button>
        </div>
        <div class="sheet-footer">
          <button class="quiet-pill" id="story-back">← Back</button>
          <span style="font-size:12px;color:var(--text-muted)">Summary</span>
          <button class="quiet-pill" id="story-restart">Restart</button>
        </div>
      `;
      this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
      this.sheetEl.querySelector("#story-back").onclick = () => this.back();
      this.sheetEl.querySelector("#story-restart").onclick = () => {
        this.step = 0;
        this.render();
      };
      this.sheetEl.querySelector("#story-copy").onclick = async () => {
        await navigator.clipboard.writeText(this.tour.explain || "");
        playSound("walk_done");
        this.sheetEl.querySelector("#story-copy").textContent = "Copied ✓";
      };
      return;
    }

    const cur = steps[this.step];
    this.onFocusFiles(cur.file ? [cur.file] : []);

    this.sheetEl.innerHTML = `
      <div class="sheet-header">
        <span class="sheet-title">Story · Step ${this.step + 1} of ${steps.length}</span>
        <button class="quiet-pill" id="sheet-close">✕</button>
      </div>
      <div class="sheet-body">
        <div style="display:flex;gap:4px">
          ${steps
            .map(
              (_, i) =>
                `<div style="flex:1;height:4px;border-radius:4px;background:${
                  i <= this.step ? "var(--accent-primary)" : "var(--control-bg)"
                }"></div>`
            )
            .join("")}
        </div>
        <h2 style="font-size:18px;line-height:1.3">${esc(cur.title)}</h2>
        <p style="font-size:13.5px;line-height:1.6;color:var(--text-secondary)">${esc(cur.text)}</p>
        ${
          cur.file
            ? `<button class="glass-pill" id="story-open-file"><span class="mono">${esc(cur.file)}</span> → Open code</button>`
            : ""
        }
      </div>
      <div class="sheet-footer">
        <button class="quiet-pill" id="story-back" ${this.step === 0 ? "disabled" : ""}>← Back</button>
        <span style="font-size:12px;color:var(--text-muted)">${this.step + 1} / ${steps.length}</span>
        <button class="main-pill" id="story-next">${this.step === steps.length - 1 ? "Finish →" : "Next →"}</button>
      </div>
    `;

    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
    this.sheetEl.querySelector("#story-back").onclick = () => this.back();
    this.sheetEl.querySelector("#story-next").onclick = () => this.next();
    const openBtn = this.sheetEl.querySelector("#story-open-file");
    if (openBtn) {
      openBtn.onclick = () => {
        playSound("select");
        this.onOpenFile(cur.file, 1);
      };
    }
  }
}
