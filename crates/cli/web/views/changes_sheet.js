// Changes Tab & Diff Sheet matching crates/app-gpui/src/views/changes.rs + diff_sheet.rs:
// Synced to TabFocus::Changes on the 3D canvas (modified/added/deleted/caller tinting),
// commit/merge-base picker, Copy note for Claude/agent, Open in editor, Walk changes on map.

import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export class ChangesSheet {
  constructor(sheetEl, { onSyncChanges, onStartWalk, onOpenFile, onClose }) {
    this.sheetEl = sheetEl;
    this.onSyncChanges = onSyncChanges;
    this.onStartWalk = onStartWalk;
    this.onOpenFile = onOpenFile;
    this.onClose = onClose;
    this.since = "";
    this.data = null;
    this.commits = [];
  }

  async open(since = "") {
    this.since = since;
    this.sheetEl.classList.remove("hidden");
    this.sheetEl.innerHTML = `<div class="sheet-header"><span class="sheet-title">Changes</span><button class="quiet-pill" id="sheet-close">✕</button></div><div class="sheet-body">Checking git diff &amp; callers…</div>`;
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();

    const [chgRes, cmtRes] = await Promise.all([
      fetch(`/api/changes${since ? `?since=${encodeURIComponent(since)}` : ""}`),
      fetch("/api/changes/commits"),
    ]);
    if (cmtRes.ok) {
      const c = await cmtRes.json();
      this.commits = c.commits || [];
    }
    if (chgRes.ok) {
      this.data = await chgRes.json();
      this.render();
    }
  }

  render() {
    const d = this.data || {};
    const impact = d.impact || {};
    const changed = impact.changed || [];
    const affected = impact.affected || [];
    const notes = d.claudeNotes || {};
    const tests = d.testCommands || {};

    const modified = [];
    const added = [];
    const deleted = [];
    for (const c of changed) {
      if (c.status === "added") added.push(c.path);
      else if (c.status === "deleted") deleted.push(c.path);
      else modified.push(c.path);
    }
    const callers = affected.map((a) => a.path);

    this.onSyncChanges({
      active: changed.length > 0 || callers.length > 0,
      modified,
      added,
      deleted,
      callers,
      focused_file: null,
    });

    this.sheetEl.innerHTML = `
      <div class="sheet-header">
        <span class="sheet-title">Changes</span>
        <div style="display:flex;gap:6px;align-items:center">
          <select id="changes-since" class="quiet-pill" style="max-width:170px">
            <option value="" ${this.since === "" ? "selected" : ""}>Uncommitted (HEAD)</option>
            <option value="main" ${this.since === "main" ? "selected" : ""}>Branch vs main</option>
            ${this.commits
              .slice(0, 12)
              .map(
                (c) =>
                  `<option value="${esc(c.hash)}" ${this.since === c.hash ? "selected" : ""}>${esc(c.short)} ${esc(c.subject.slice(0, 22))}</option>`
              )
              .join("")}
          </select>
          <button class="quiet-pill" id="sheet-close">✕</button>
        </div>
      </div>
      <div class="sheet-body">
        ${
          d.status !== "has_changes"
            ? `<div class="glass-card" style="padding:14px;color:var(--text-secondary)">${esc(d.message || "Working tree is clean — no uncommitted changes.")}</div>`
            : `
            <div style="display:flex;gap:8px;flex-wrap:wrap">
              <button class="main-pill" id="changes-walk">Walk ${changed.length} changes on map</button>
            </div>
            <div style="font-size:12px;font-weight:700;color:var(--text-muted);text-transform:uppercase">Changed files (${changed.length})</div>
            ${changed
              .map(
                (c) => `
              <div class="glass-card" style="padding:12px;display:flex;flex-direction:column;gap:8px">
                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                  <span class="mono" style="font-size:12.5px;font-weight:700">${esc(c.path)}</span>
                  <span class="badge-pill">${esc(c.status || "modified")}</span>
                </div>
                <div style="display:flex;gap:6px;flex-wrap:wrap">
                  <button class="quiet-pill ch-open" data-path="${esc(c.path)}">Open code</button>
                  <button class="quiet-pill ch-focus" data-path="${esc(c.path)}">Show on map</button>
                  ${
                    notes[c.path]
                      ? `<button class="quiet-pill ch-copy" data-path="${esc(c.path)}">Copy note for agent</button>`
                      : ""
                  }
                </div>
                ${
                  tests[c.path]
                    ? `<div class="mono" style="font-size:11px;color:var(--accent-success)">Test: ${esc(tests[c.path])}</div>`
                    : ""
                }
              </div>`
              )
              .join("")}
            ${
              affected.length > 0
                ? `<div style="font-size:12px;font-weight:700;color:var(--accent-warning);text-transform:uppercase;margin-top:6px">Recommended before committing · Callers (${affected.length})</div>
                  ${affected
                    .slice(0, 12)
                    .map(
                      (a) => `
                    <button class="menu-item ch-open" data-path="${esc(a.path)}">
                      <span class="mono" style="font-size:12px">${esc(a.path)}</span>
                      <span style="font-size:11px;color:var(--text-muted)">caller</span>
                    </button>`
                    )
                    .join("")}`
                : ""
            }
          `
        }
      </div>
    `;

    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
    this.sheetEl.querySelector("#changes-since").onchange = (e) => this.open(e.target.value);

    const walkBtn = this.sheetEl.querySelector("#changes-walk");
    if (walkBtn) {
      walkBtn.onclick = () => {
        playSound("view");
        this.onStartWalk({
          active: true,
          title: "Changes walkthrough",
          current: 0,
          bridge_index: null,
          stops: changed.map((c) => ({
            file: c.path,
            symbol: null,
            line: 1,
            note: `Changed (${c.status || "modified"})`,
          })),
        });
      };
    }

    for (const btn of this.sheetEl.querySelectorAll(".ch-open")) {
      btn.onclick = () => {
        playSound("select");
        this.onOpenFile(btn.dataset.path, 1);
      };
    }
    for (const btn of this.sheetEl.querySelectorAll(".ch-focus")) {
      btn.onclick = () => {
        playSound("select");
        this.onSyncChanges({
          active: true,
          modified,
          added,
          deleted,
          callers,
          focused_file: btn.dataset.path,
        });
      };
    }
    for (const btn of this.sheetEl.querySelectorAll(".ch-copy")) {
      btn.onclick = async () => {
        const txt = notes[btn.dataset.path] || "";
        await navigator.clipboard.writeText(txt);
        playSound("walk_done");
        btn.textContent = "Copied ✓";
      };
    }
  }
}
