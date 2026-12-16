// Modals & Popovers matching Desktop:
// - Cmd+K Fuzzy Search Modal (/api/search)
// - Cmd+, 3-Tab Settings Modal (General / Themes / Agents) synced to Desktop settings.json
// - Theme Quick Popover
// - Project Switcher Popover & Folder Browser Modal (/api/fs/list)

import { configureSound, playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function applyThemeTokens(themeObj) {
  if (!themeObj || !themeObj.css) return;
  const root = document.documentElement;
  for (const [k, v] of Object.entries(themeObj.css)) {
    root.style.setProperty(k, v);
  }
  root.dataset.themeMode = themeObj.mode || "dark";
}

export class SearchModal {
  constructor(backdropEl, { onOpenFile }) {
    this.backdropEl = backdropEl;
    this.onOpenFile = onOpenFile;
    this.timer = null;
  }

  open() {
    this.backdropEl.classList.remove("hidden");
    this.backdropEl.innerHTML = `
      <div class="glass-card modal-panel">
        <div class="sheet-header">
          <input class="text-input" id="search-input" placeholder="Search files and symbols…" autofocus />
          <button class="quiet-pill" id="search-close" style="margin-left:8px">Esc</button>
        </div>
        <div class="sheet-body" id="search-results" style="max-height:420px"></div>
      </div>
    `;
    const input = this.backdropEl.querySelector("#search-input");
    const results = this.backdropEl.querySelector("#search-results");
    this.backdropEl.querySelector("#search-close").onclick = () => this.close();
    this.backdropEl.onclick = (e) => {
      if (e.target === this.backdropEl) this.close();
    };

    const run = async (q) => {
      const res = await fetch(`/api/search?q=${encodeURIComponent(q)}`);
      if (!res.ok) return;
      const data = await res.json();
      const items = data.results || [];
      if (items.length === 0) {
        results.innerHTML = `<div style="color:var(--text-muted);font-size:13px">No matches.</div>`;
        return;
      }
      results.innerHTML = items
        .map(
          (r) => `
          <button class="menu-item sr-item" data-path="${esc(r.path)}" data-line="${r.line || 1}">
            <div style="display:flex;flex-direction:column;gap:2px">
              <strong class="mono" style="font-size:13px">${esc(r.name)}</strong>
              <span class="mono" style="font-size:11px;color:var(--text-muted)">${esc(r.path)}:${r.line || 1}</span>
            </div>
            <span class="badge-pill">${esc(r.kind)}</span>
          </button>`
        )
        .join("");
      for (const btn of results.querySelectorAll(".sr-item")) {
        btn.onclick = () => {
          playSound("select");
          this.close();
          this.onOpenFile(btn.dataset.path, parseInt(btn.dataset.line, 10) || 1);
        };
      }
    };

    input.addEventListener("input", () => {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => run(input.value), 100);
    });
    run("");
    setTimeout(() => input.focus(), 20);
  }

  close() {
    this.backdropEl.classList.add("hidden");
  }
}

export class SettingsModal {
  constructor(backdropEl, { getSystemMode, onThemeChanged }) {
    this.backdropEl = backdropEl;
    this.getSystemMode = getSystemMode;
    this.onThemeChanged = onThemeChanged;
    this.tab = "general";
    this.data = null;
  }

  async open(tab = "general") {
    this.tab = tab;
    this.backdropEl.classList.remove("hidden");
    await this.reload();
  }

  async reload() {
    const res = await fetch(`/api/settings?system=${encodeURIComponent(this.getSystemMode())}`);
    if (!res.ok) return;
    this.data = await res.json();
    this._applySettingsSideEffects(this.data);
    this.render();
  }

  _applySettingsSideEffects(data) {
    if (!data) return;
    applyThemeTokens(data.active_theme);
    const s = data.settings || {};
    document.documentElement.classList.toggle("less-motion", Boolean(s.less_motion));
    configureSound(s.sounds !== false, s.sound_loudness || "quiet");
    if (this.onThemeChanged) this.onThemeChanged(data);
  }

  async update(patch) {
    const res = await fetch(`/api/settings?system=${encodeURIComponent(this.getSystemMode())}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(patch),
    });
    if (!res.ok) return;
    this.data = await res.json();
    this._applySettingsSideEffects(this.data);
    this.render();
  }

  render() {
    const d = this.data || {};
    const s = d.settings || {};
    const themes = d.themes || [];
    const activeId = JSON.stringify(d.active_theme?.id);

    let bodyHtml = "";
    if (this.tab === "general") {
      bodyHtml = `
        <div class="glass-card" style="padding:14px;display:flex;justify-content:space-between;align-items:center">
          <div>
            <strong>External editor</strong>
            <div style="font-size:12px;color:var(--text-secondary)">Used when clicking "Open in editor"</div>
          </div>
          <select id="set-editor" class="quiet-pill">
            ${(d.editors || [])
              .map(
                (e) =>
                  `<option value="${esc(e.id)}" ${s.editor === e.id ? "selected" : ""}>${esc(e.label)}</option>`
              )
              .join("")}
          </select>
        </div>

        <div class="glass-card" style="padding:14px;display:flex;justify-content:space-between;align-items:center">
          <div>
            <strong>UI sounds</strong>
            <div style="font-size:12px;color:var(--text-secondary)">Synthesized Web Audio feedback</div>
          </div>
          <div style="display:flex;gap:8px;align-items:center">
            <select id="set-loudness" class="quiet-pill">
              ${(d.loudness_options || [])
                .map(
                  (l) =>
                    `<option value="${esc(l.id)}" ${s.sound_loudness === l.id ? "selected" : ""}>${esc(l.label)}</option>`
                )
                .join("")}
            </select>
            <input type="checkbox" id="set-sounds" ${s.sounds !== false ? "checked" : ""} />
          </div>
        </div>

        <div class="glass-card" style="padding:14px;display:flex;justify-content:space-between;align-items:center">
          <div>
            <strong>Less motion</strong>
            <div style="font-size:12px;color:var(--text-secondary)">Views change immediately with minimal animation</div>
          </div>
          <input type="checkbox" id="set-less-motion" ${s.less_motion ? "checked" : ""} />
        </div>

        <div class="glass-card" style="padding:14px;display:flex;justify-content:space-between;align-items:center">
          <div>
            <strong>und CLI version</strong>
            <div style="font-size:12px;color:var(--text-secondary)">Update anytime with <code class="mono">cargo binstall und-cli</code></div>
          </div>
          <span class="badge-pill mono">v${esc(d.version || "0.2.4")}</span>
        </div>
      `;
    } else if (this.tab === "themes") {
      bodyHtml = `
        <div style="display:flex;justify-content:space-between;align-items:center">
          <button class="quiet-pill" id="theme-follow-os">Follow OS appearance</button>
          <label class="quiet-pill" style="cursor:pointer">
            Import Ghostty / Zed / iTerm2
            <input type="file" id="theme-import-file" accept=".json,.itermcolors,.plist,.xml,*" style="display:none" />
          </label>
        </div>
        <div class="theme-grid">
          ${themes
            .map((t) => {
              const sw = t.swatch || {};
              const isAct = JSON.stringify(t.id) === activeId;
              return `
                <button class="theme-swatch ${isAct ? "active" : ""}" data-id='${esc(JSON.stringify(t.id))}' data-mode="${esc(t.mode)}" style="background:${esc(sw.bg)};color:${esc(sw.fg)}">
                  <div style="display:flex;justify-content:space-between;align-items:center">
                    <strong style="font-size:13px">${esc(t.name)}</strong>
                    <span style="font-size:10px;opacity:0.75">${esc(t.mode)}</span>
                  </div>
                  <div style="height:4px;border-radius:4px;background:${esc(sw.bar)}"></div>
                  <div class="swatch-dots">
                    ${(sw.dots || []).map((c) => `<span class="swatch-dot" style="background:${esc(c)}"></span>`).join("")}
                  </div>
                </button>`;
            })
            .join("")}
        </div>
      `;
    } else {
      const installed = d.installed_agents || [];
      bodyHtml = `
        <div style="font-size:12.5px;color:var(--text-secondary)">
          Shared with Desktop (<code class="mono">settings.json</code>). Detected local coding agents:
        </div>
        ${
          installed.length === 0
            ? `<div class="glass-card" style="padding:14px;color:var(--text-secondary)">No coding agent CLIs found on PATH (Claude Code, Codex).</div>`
            : installed
                .map(
                  (a) => `
              <div class="glass-card" style="padding:12px;display:flex;justify-content:space-between;align-items:center">
                <div>
                  <strong>${esc(a.name)}</strong>
                  <div class="mono" style="font-size:11px;color:var(--text-muted)">${esc(a.path)}</div>
                </div>
                <span class="badge-pill saved">${esc(a.version || "installed")}</span>
              </div>`
                )
                .join("")
        }
      `;
    }

    this.backdropEl.innerHTML = `
      <div class="glass-card modal-panel">
        <div class="sheet-header">
          <div class="tab-capsule">
            <button class="tab-btn ${this.tab === "general" ? "active" : ""}" data-stab="general">General</button>
            <button class="tab-btn ${this.tab === "themes" ? "active" : ""}" data-stab="themes">Themes</button>
            <button class="tab-btn ${this.tab === "agents" ? "active" : ""}" data-stab="agents">Agents</button>
          </div>
          <button class="quiet-pill" id="settings-close">✕</button>
        </div>
        <div class="sheet-body">${bodyHtml}</div>
      </div>
    `;

    this.backdropEl.querySelector("#settings-close").onclick = () => this.close();
    this.backdropEl.onclick = (e) => {
      if (e.target === this.backdropEl) this.close();
    };
    for (const btn of this.backdropEl.querySelectorAll("[data-stab]")) {
      btn.onclick = () => {
        playSound("view");
        this.tab = btn.dataset.stab;
        this.render();
      };
    }

    if (this.tab === "general") {
      this.backdropEl.querySelector("#set-editor").onchange = (e) => this.update({ editor: e.target.value });
      this.backdropEl.querySelector("#set-sounds").onchange = (e) => this.update({ sounds: e.target.checked });
      this.backdropEl.querySelector("#set-loudness").onchange = (e) => this.update({ sound_loudness: e.target.value });
      this.backdropEl.querySelector("#set-less-motion").onchange = (e) => this.update({ less_motion: e.target.checked });
    } else if (this.tab === "themes") {
      this.backdropEl.querySelector("#theme-follow-os").onclick = () => {
        playSound("select");
        this.update({ follow_system: true });
      };
      for (const sw of this.backdropEl.querySelectorAll(".theme-swatch")) {
        sw.onclick = () => {
          playSound("select");
          this.update({ select_theme: JSON.parse(sw.dataset.id), mode: sw.dataset.mode });
        };
      }
      const imp = this.backdropEl.querySelector("#theme-import-file");
      imp.onchange = async () => {
        const file = imp.files?.[0];
        if (!file) return;
        const content = await file.text();
        const ext = file.name.includes(".") ? file.name.split(".").pop() : null;
        const name = file.name.replace(/\.[^.]+$/, "");
        const res = await fetch(`/api/settings/theme/import?system=${encodeURIComponent(this.getSystemMode())}`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ name, extension: ext, content }),
        });
        if (res.ok) {
          playSound("walk_done");
          this.data = await res.json();
          this._applySettingsSideEffects(this.data);
          this.render();
        }
      };
    }
  }

  close() {
    this.backdropEl.classList.add("hidden");
  }
}

export class FolderBrowserModal {
  constructor(backdropEl, { onOpenProject }) {
    this.backdropEl = backdropEl;
    this.onOpenProject = onOpenProject;
    this.currentPath = "";
  }

  async open(path = "") {
    this.backdropEl.classList.remove("hidden");
    const res = await fetch(`/api/fs/list${path ? `?path=${encodeURIComponent(path)}` : ""}`);
    if (!res.ok) return;
    const data = await res.json();
    this.currentPath = data.path || "";
    const entries = data.entries || [];

    this.backdropEl.innerHTML = `
      <div class="glass-card modal-panel">
        <div class="sheet-header">
          <span class="sheet-title">Open project folder</span>
          <button class="quiet-pill" id="fb-close">✕</button>
        </div>
        <div class="sheet-body">
          <div style="display:flex;gap:8px">
            <input class="text-input mono" id="fb-path" value="${esc(this.currentPath)}" />
            <button class="main-pill" id="fb-open-here">Open</button>
          </div>
          ${data.parent ? `<button class="menu-item fb-dir" data-path="${esc(data.parent)}">↑ Parent folder</button>` : ""}
          <div style="display:flex;flex-direction:column;gap:4px">
            ${entries
              .map(
                (e) => `
              <button class="menu-item fb-dir" data-path="${esc(e.path)}">
                <span>📁 ${esc(e.name)}</span>
                ${e.isGitRepo ? `<span class="badge-pill saved">git</span>` : ""}
              </button>`
              )
              .join("")}
          </div>
        </div>
      </div>
    `;

    this.backdropEl.querySelector("#fb-close").onclick = () => this.close();
    this.backdropEl.onclick = (e) => {
      if (e.target === this.backdropEl) this.close();
    };
    this.backdropEl.querySelector("#fb-open-here").onclick = () => {
      const p = this.backdropEl.querySelector("#fb-path").value.trim();
      if (p) {
        this.close();
        this.onOpenProject(p);
      }
    };
    for (const btn of this.backdropEl.querySelectorAll(".fb-dir")) {
      btn.onclick = () => this.open(btn.dataset.path);
    }
  }

  close() {
    this.backdropEl.classList.add("hidden");
  }
}
