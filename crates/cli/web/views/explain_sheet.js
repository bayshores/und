// Explain, Make Yours, Lights On, Catch-Up, and Screenshots Drawer
// matching crates/app-gpui/src/views/{welcome/explain_view.rs, make_yours_view.rs,
// screens_view.rs, catchup_sheet.rs}.

import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export class ExplainAndLightsSheet {
  constructor(sheetEl, { onSetLayout, onSetLights, onOpenFile, onClose }) {
    this.sheetEl = sheetEl;
    this.onSetLayout = onSetLayout;
    this.onSetLights = onSetLights;
    this.onOpenFile = onOpenFile;
    this.onClose = onClose;
  }

  async openExplain() {
    this.sheetEl.classList.remove("hidden");
    this.sheetEl.innerHTML = `<div class="sheet-header"><span class="sheet-title">Explain &amp; Make Yours</span><button class="quiet-pill" id="sheet-close">✕</button></div><div class="sheet-body">Loading features…</div>`;
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();

    const res = await fetch("/api/explain/status");
    if (!res.ok) return;
    const data = await res.json();
    const features = data.features || [];
    const agents = data.installed_agents || [];

    this.sheetEl.innerHTML = `
      <div class="sheet-header">
        <span class="sheet-title">Explain &amp; Make Yours</span>
        <button class="quiet-pill" id="sheet-close">✕</button>
      </div>
      <div class="sheet-body">
        <div style="display:flex;flex-direction:column;gap:8px">
          <div style="font-size:12px;font-weight:700;color:var(--text-muted);text-transform:uppercase">Map Layout</div>
          <div style="display:flex;gap:6px;flex-wrap:wrap">
            ${["exact", "strips", "islands", "building", "commands"]
              .map(
                (l) =>
                  `<button class="glass-pill layout-btn" data-layout="${l}">${l[0].toUpperCase() + l.slice(1)}</button>`
              )
              .join("")}
          </div>
        </div>

        ${
          features.length > 0
            ? `
            <div style="font-size:12px;font-weight:700;color:var(--text-muted);text-transform:uppercase;margin-top:6px">Features (${features.length})</div>
            ${features
              .map(
                (f) => `
              <div class="glass-card" style="padding:11px 13px;display:flex;flex-direction:column;gap:4px">
                <div style="display:flex;justify-content:space-between;align-items:center">
                  <strong>${esc(f.name)}</strong>
                  <span class="badge-pill">${f.functions} fns</span>
                </div>
                ${f.summary ? `<div style="font-size:12px;color:var(--text-secondary)">${esc(f.summary)}</div>` : ""}
              </div>`
              )
              .join("")}`
            : `
            <div class="glass-card" style="padding:14px;display:flex;flex-direction:column;gap:10px">
              <strong>Group this codebase into features</strong>
              <p style="font-size:12.5px;color:var(--text-secondary);line-height:1.5">
                Estimated ~${(data.estimated_tokens || 1200).toLocaleString()} tokens across ${data.file_count || 0} files.
                Run <code class="mono">und explain --run</code> in your terminal or via an installed coding agent:
              </p>
              <div style="display:flex;gap:6px;flex-wrap:wrap">
                ${
                  agents.length > 0
                    ? agents.map((a) => `<span class="badge-pill saved">${esc(a.name)} ready</span>`).join("")
                    : `<span class="badge-pill">No local agent CLI detected</span>`
                }
              </div>
              <button class="main-pill" id="copy-explain-cmd">Copy <code>und explain --run</code></button>
            </div>`
        }
      </div>
    `;

    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
    for (const btn of this.sheetEl.querySelectorAll(".layout-btn")) {
      btn.onclick = () => {
        playSound("view");
        this.onSetLayout(btn.dataset.layout);
      };
    }
    const copyBtn = this.sheetEl.querySelector("#copy-explain-cmd");
    if (copyBtn) {
      copyBtn.onclick = async () => {
        await navigator.clipboard.writeText("und explain --run");
        playSound("walk_done");
        copyBtn.textContent = "Copied ✓";
      };
    }
  }

  async openLights() {
    this.sheetEl.classList.remove("hidden");
    this.sheetEl.innerHTML = `<div class="sheet-header"><span class="sheet-title">Lights On</span><button class="quiet-pill" id="sheet-close">✕</button></div><div class="sheet-body">Loading Lights On…</div>`;
    this.sheetEl.querySelector("#sheet-close").onclick = () => {
      this.onSetLights({ active: false, lit_features: [], dimmed_files: [] });
      this.onClose();
    };

    const res = await fetch("/api/lights");
    if (!res.ok) return;
    const data = await res.json();
    const features = data.features || [];
    const litIndices = features.filter((f) => f.state === "lit").map((f) => f.index);
    this.onSetLights({ active: Boolean(data.available), lit_features: litIndices, dimmed_files: [] });

    this.sheetEl.innerHTML = `
      <div class="sheet-header">
        <span class="sheet-title">Lights On · ${data.lit_count || 0}/${data.total_count || 0}</span>
        <button class="quiet-pill" id="sheet-close">✕</button>
      </div>
      <div class="sheet-body">
        ${
          !data.available
            ? `<div class="glass-card" style="padding:14px;color:var(--text-secondary)">Run <code class="mono">und explain --run</code> first to unlock feature Lights On.</div>`
            : `
            ${
              data.spoken
                ? `<div class="glass-card" style="padding:13px;font-size:13px;line-height:1.55">
                    <div style="font-size:11px;font-weight:700;color:var(--accent-success);text-transform:uppercase;margin-bottom:6px">Say it out loud</div>
                    <div>${esc(data.spoken)}</div>
                    <button class="quiet-pill" id="lights-copy" style="margin-top:8px">Copy paragraph</button>
                  </div>`
                : ""
            }
            ${features
              .map(
                (f) => `
              <div class="glass-card" style="padding:12px;display:flex;flex-direction:column;gap:8px">
                <div style="display:flex;justify-content:space-between;align-items:center">
                  <strong>${f.state === "lit" ? "💡 " : "○ "}${esc(f.name)}</strong>
                  <span class="badge-pill ${f.state === "lit" ? "saved" : ""}">${f.state === "lit" ? "Lit" : `~${f.minutes}m`}</span>
                </div>
                <input class="text-input light-input" data-idx="${f.index}" value="${esc(f.said || "")}" placeholder="Explain this feature in your own words…" />
                <button class="quiet-pill light-save" data-idx="${f.index}" style="align-self:flex-start">Save &amp; light up</button>
              </div>`
              )
              .join("")}
          `
        }
      </div>
    `;

    this.sheetEl.querySelector("#sheet-close").onclick = () => {
      this.onSetLights({ active: false, lit_features: [], dimmed_files: [] });
      this.onClose();
    };
    const copyBtn = this.sheetEl.querySelector("#lights-copy");
    if (copyBtn) {
      copyBtn.onclick = async () => {
        await navigator.clipboard.writeText(data.spoken || "");
        playSound("walk_done");
        copyBtn.textContent = "Copied ✓";
      };
    }
    for (const btn of this.sheetEl.querySelectorAll(".light-save")) {
      btn.onclick = async () => {
        const idx = parseInt(btn.dataset.idx, 10);
        const inp = this.sheetEl.querySelector(`.light-input[data-idx="${idx}"]`);
        const said = (inp?.value || "").trim();
        if (!said) return;
        playSound("light_up");
        await fetch("/api/lights/mark", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ feature_index: idx, said }),
        });
        this.openLights();
      };
    }
  }

  async openCatchUp() {
    this.sheetEl.classList.remove("hidden");
    this.sheetEl.innerHTML = `<div class="sheet-header"><span class="sheet-title">Catch-Up</span><button class="quiet-pill" id="sheet-close">✕</button></div><div class="sheet-body">Checking recent agent activity…</div>`;
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();

    const res = await fetch("/api/catchup");
    if (!res.ok) return;
    const data = await res.json();
    const events = data.recent_events || [];
    const sessions = data.sessions || [];

    this.sheetEl.innerHTML = `
      <div class="sheet-header">
        <span class="sheet-title">While you were away</span>
        <button class="quiet-pill" id="sheet-close">✕</button>
      </div>
      <div class="sheet-body">
        <div class="glass-card" style="padding:12px;display:flex;justify-content:space-between">
          <span>Understood marks saved</span>
          <strong>${data.understood_count || 0}</strong>
        </div>
        <div style="font-size:12px;font-weight:700;color:var(--text-muted);text-transform:uppercase">Agent sessions (${sessions.length})</div>
        ${
          events.length === 0
            ? `<div style="font-size:13px;color:var(--text-secondary)">No recent agent trail events recorded in <code class="mono">.und/trail.db</code> yet.</div>`
            : events
                .slice(0, 15)
                .map(
                  (e) => `
              <button class="menu-item cu-open" data-path="${esc(e.path || "")}">
                <span class="mono" style="font-size:12px">${esc(e.path || e.detail || "event")}</span>
                <span class="badge-pill">${esc(e.agent)} · ${esc(e.kind)}</span>
              </button>`
                )
                .join("")
        }
      </div>
    `;
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
    for (const btn of this.sheetEl.querySelectorAll(".cu-open")) {
      if (!btn.dataset.path) continue;
      btn.onclick = () => this.onOpenFile(btn.dataset.path, 1);
    }
  }
}
