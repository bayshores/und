// Quiz Tab Side Sheet matching crates/app-gpui/src/views/quiz_sheet.rs:
// Parser-grounded questions (/api/quiz) synced to clickable A/B/C/D badges
// rendered directly on the 3D canvas via und-scene!

import { playSound } from "/web/sound/synth.js";

function esc(s) {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export class QuizSheet {
  constructor(sheetEl, { onSyncBadges, onOpenFile, onClose }) {
    this.sheetEl = sheetEl;
    this.onSyncBadges = onSyncBadges;
    this.onOpenFile = onOpenFile;
    this.onClose = onClose;
    this.questions = [];
    this.index = 0;
    this.picked = null;
    this.score = 0;
    this.seed = 1;
  }

  async open(seed = 1) {
    this.seed = seed;
    this.sheetEl.classList.remove("hidden");
    this.sheetEl.innerHTML = `<div class="sheet-header"><span class="sheet-title">Quiz</span><button class="quiet-pill" id="sheet-close">✕</button></div><div class="sheet-body">Generating questions from the code…</div>`;
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();

    const res = await fetch(`/api/quiz?seed=${seed}`);
    if (!res.ok) return;
    const data = await res.json();
    this.questions = data.questions || [];
    this.index = 0;
    this.picked = null;
    this.score = 0;
    this.render();
  }

  pickChoice(choiceIdx) {
    if (this.picked !== null) return;
    const q = this.questions[this.index];
    if (!q) return;
    this.picked = choiceIdx;
    if (choiceIdx === q.answer) {
      this.score++;
      playSound("walk_done");
    } else {
      playSound("error");
    }
    this.render();
  }

  render() {
    if (this.questions.length === 0) {
      this.onSyncBadges([]);
      this.sheetEl.innerHTML = `
        <div class="sheet-header"><span class="sheet-title">Quiz</span><button class="quiet-pill" id="sheet-close">✕</button></div>
        <div class="sheet-body"><p style="color:var(--text-secondary)">Not enough linked functions to build a quiz for this project yet.</p></div>
      `;
      this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
      return;
    }

    if (this.index >= this.questions.length) {
      this.onSyncBadges([]);
      this.sheetEl.innerHTML = `
        <div class="sheet-header"><span class="sheet-title">Quiz complete</span><button class="quiet-pill" id="sheet-close">✕</button></div>
        <div class="sheet-body">
          <div style="font-size:28px;font-weight:700">${this.score} / ${this.questions.length}</div>
          <p style="color:var(--text-secondary)">Every question was grounded directly in your codebase's call &amp; import graph.</p>
          <button class="main-pill" id="quiz-new">New set of questions</button>
        </div>
      `;
      this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
      this.sheetEl.querySelector("#quiz-new").onclick = () => this.open(this.seed + 1);
      return;
    }

    const q = this.questions[this.index];
    const badges = (q.choices || []).map((ch, i) => ({
      index: i,
      letter: ch.letter,
      file: ch.file,
      symbol: null,
      state:
        this.picked === null
          ? "idle"
          : i === q.answer
          ? "correct"
          : i === this.picked
          ? "wrong"
          : "idle",
    }));
    this.onSyncBadges(badges);

    this.sheetEl.innerHTML = `
      <div class="sheet-header">
        <span class="sheet-title">Quiz · ${this.index + 1} of ${this.questions.length}</span>
        <span class="badge-pill">Score ${this.score}</span>
      </div>
      <div class="sheet-body">
        <div style="font-size:15px;font-weight:700;line-height:1.45">${esc(q.prompt)}</div>
        <div style="font-size:12px;color:var(--text-muted)">Click an option below or click its A/B/C/D badge on the 3D map.</div>
        <div style="display:flex;flex-direction:column;gap:8px">
          ${(q.choices || [])
            .map((ch, i) => {
              let cls = "";
              if (this.picked !== null) {
                if (i === q.answer) cls = "correct";
                else if (i === this.picked) cls = "wrong";
              }
              return `
                <button class="quiz-choice-btn ${cls}" data-idx="${i}">
                  <span class="quiz-letter">${esc(ch.letter)}</span>
                  <span class="mono" style="font-size:12.5px">${esc(ch.label)}</span>
                </button>`;
            })
            .join("")}
        </div>
        ${
          this.picked !== null
            ? `<div class="glass-card" style="padding:12px;font-size:12.5px;line-height:1.5;color:var(--text-secondary)">
                <strong style="color:${this.picked === q.answer ? "var(--accent-success)" : "var(--accent-danger)"}">
                  ${this.picked === q.answer ? "Right!" : "Not quite."}
                </strong>
                <div style="margin-top:4px">${esc(q.explanation)}</div>
                ${q.file ? `<button class="quiet-pill" id="quiz-open-file" style="margin-top:8px">Open ${esc(q.file)}</button>` : ""}
              </div>`
            : ""
        }
      </div>
      <div class="sheet-footer">
        <button class="quiet-pill" id="sheet-close">Close</button>
        ${
          this.picked !== null
            ? `<button class="main-pill" id="quiz-next">${this.index === this.questions.length - 1 ? "See score →" : "Next question →"}</button>`
            : `<span style="font-size:12px;color:var(--text-muted)">Pick A, B, C, or D</span>`
        }
      </div>
    `;

    for (const btn of this.sheetEl.querySelectorAll(".quiz-choice-btn")) {
      btn.onclick = () => this.pickChoice(parseInt(btn.dataset.idx, 10));
    }
    this.sheetEl.querySelector("#sheet-close").onclick = () => this.onClose();
    const nextBtn = this.sheetEl.querySelector("#quiz-next");
    if (nextBtn) {
      nextBtn.onclick = () => {
        playSound("walk_step");
        this.index++;
        this.picked = null;
        this.render();
      };
    }
    const openBtn = this.sheetEl.querySelector("#quiz-open-file");
    if (openBtn) {
      openBtn.onclick = () => this.onOpenFile(q.file, 1);
    }
  }
}
