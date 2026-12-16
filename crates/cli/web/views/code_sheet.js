// Bottom Code Sheet matching crates/app-gpui/src/views/code_sheet.rs:
// Tree-sitter syntax-highlighted lines from /api/file/highlighted, plain-English
// line glosses, Pin/Unpin (P), Open in external editor, and Outline symbols jump.

import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function renderHighlightedLine(text, spans) {
  if (!spans || spans.length === 0) return esc(text);
  // UTF-8 byte offsets from Rust tree-sitter -> decode via TextEncoder/Decoder
  const bytes = new TextEncoder().encode(text);
  const dec = new TextDecoder();
  let html = "";
  let pos = 0;
  for (const [start, end, tok] of spans) {
    if (start > pos && start <= bytes.length) {
      html += esc(dec.decode(bytes.slice(pos, start)));
    }
    if (start < end && end <= bytes.length) {
      html += `<span class="tok-${esc(tok)}">${esc(dec.decode(bytes.slice(start, end)))}</span>`;
      pos = end;
    }
  }
  if (pos < bytes.length) {
    html += esc(dec.decode(bytes.slice(pos)));
  }
  return html;
}

export class CodeSheet {
  constructor(el, { onClose }) {
    this.el = el;
    this.onClose = onClose;
    this.currentPath = null;
    this.currentLine = 1;
    this.pinned = false;
  }

  async open(path, focusLine = 1) {
    if (!path) return;
    this.currentPath = path;
    this.currentLine = focusLine;
    this.el.classList.remove("hidden");
    this.el.innerHTML = `<div class="sheet-header"><span class="mono">${esc(path)}</span><button class="quiet-pill" id="code-close">✕</button></div><div class="code-scroll" style="padding:20px;color:var(--text-muted)">Loading ${esc(path)}…</div>`;
    this.el.querySelector("#code-close").onclick = () => this.close();

    try {
      const res = await fetch(`/api/file/highlighted?path=${encodeURIComponent(path)}`);
      if (!res.ok) {
        this.el.querySelector(".code-scroll").textContent = "Could not load file.";
        return;
      }
      const data = await res.json();
      this.pinned = Boolean(data.pinned);
      this._render(data, focusLine);
    } catch (err) {
      this.el.querySelector(".code-scroll").textContent = String(err);
    }
  }

  _render(data, focusLine) {
    const symbols = data.symbols || [];
    const lines = data.lines || [];

    this.el.innerHTML = `
      <div class="sheet-header">
        <div style="display:flex;flex-direction:column;gap:2px;min-width:0">
          <div style="display:flex;align-items:center;gap:8px">
            <span class="mono" style="font-size:13.5px;font-weight:700">${esc(data.path)}</span>
            ${data.role ? `<span class="badge-pill">${esc(data.role)}</span>` : ""}
          </div>
          ${data.summary ? `<span style="font-size:12px;color:var(--text-secondary)">${esc(data.summary)}</span>` : ""}
        </div>
        <div style="display:flex;align-items:center;gap:6px">
          ${
            symbols.length > 0
              ? `<select id="code-outline" class="quiet-pill" style="max-width:190px">
                  <option value="">Jump to symbol (${symbols.length})</option>
                  ${symbols.map((s) => `<option value="${s.startLine}">${esc(s.name)} :${s.startLine}</option>`).join("")}
                </select>`
              : ""
          }
          <button class="quiet-pill ${this.pinned ? "active" : ""}" id="code-pin" title="Pin file for coding agents (P)">
            ${this.pinned ? "★ Pinned" : "☆ Pin"} <span class="kbd">P</span>
          </button>
          <button class="quiet-pill" id="code-open-editor">Open in editor</button>
          <button class="quiet-pill" id="code-close">✕</button>
        </div>
      </div>
      <div class="code-scroll" id="code-scroll">
        ${lines
          .map((l) => {
            const hl = l.line === focusLine ? "highlight" : "";
            return `
              <div class="code-row ${hl}" data-line="${l.line}">
                <span class="code-ln">${l.line}</span>
                <span class="code-line">${renderHighlightedLine(l.text, l.spans) || " "}</span>
                ${l.gloss ? `<span class="code-gloss">↳ ${esc(l.gloss)}</span>` : ""}
              </div>`;
          })
          .join("")}
      </div>
    `;

    this.el.querySelector("#code-close").onclick = () => this.close();
    this.el.querySelector("#code-pin").onclick = () => this.togglePin();
    this.el.querySelector("#code-open-editor").onclick = () => this.openInEditor();

    const outline = this.el.querySelector("#code-outline");
    if (outline) {
      outline.onchange = () => {
        const ln = parseInt(outline.value, 10);
        if (ln) this.scrollToLine(ln);
      };
    }

    if (focusLine > 1) {
      this.scrollToLine(focusLine);
    }
  }

  scrollToLine(line) {
    this.currentLine = line;
    const row = this.el.querySelector(`.code-row[data-line="${line}"]`);
    if (row) {
      row.scrollIntoView({ block: "center", behavior: "smooth" });
    }
  }

  async togglePin() {
    if (!this.currentPath) return;
    playSound("press");
    const res = await fetch("/api/pins", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: this.currentPath, action: "toggle" }),
    });
    if (res.ok) {
      const data = await res.json();
      this.pinned = (data.pins || []).includes(this.currentPath);
      const btn = this.el.querySelector("#code-pin");
      if (btn) {
        btn.classList.toggle("active", this.pinned);
        btn.innerHTML = `${this.pinned ? "★ Pinned" : "☆ Pin"} <span class="kbd">P</span>`;
      }
    }
  }

  async openInEditor() {
    if (!this.currentPath) return;
    playSound("press");
    await fetch("/api/editor/open", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: this.currentPath, line: this.currentLine }),
    });
  }

  close() {
    this.el.classList.add("hidden");
    this.currentPath = null;
    if (this.onClose) this.onClose();
  }
}
