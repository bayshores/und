// Main 1:1 Desktop Sync Web App Orchestrator
// Coordinates Welcome -> Ways In -> Toolbar [Map | Story | Quiz | Changes]
// + 3D und-scene HTML5 Canvas + Glass Sheets + SSE /api/events + Cmd+K / Cmd+,

import { SceneCanvasController } from "/web/canvas/painter.js";
import { configureSound, playSound } from "/web/sound/synth.js";
import { WelcomeView } from "/web/views/welcome.js";
import { WaysInView } from "/web/views/ways_in.js";
import { CodeSheet } from "/web/views/code_sheet.js";
import { StorySheet } from "/web/views/story_sheet.js";
import { QuizSheet } from "/web/views/quiz_sheet.js";
import { ChangesSheet } from "/web/views/changes_sheet.js";
import { ExplainAndLightsSheet } from "/web/views/explain_sheet.js";
import {
  applyThemeTokens,
  FolderBrowserModal,
  SearchModal,
  SettingsModal,
} from "/web/views/modals.js";

const state = {
  opened: false,
  workspaceName: "",
  activeTab: "map",
  settingsData: null,
  walk: null,
  eventSource: null,
};

function getSystemMode() {
  return window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches
    ? "light"
    : "dark";
}

function dismissLoadingScreen() {
  const el = document.getElementById("loading-screen");
  if (el) el.classList.add("hidden");
}

function resetWorkspaceState() {
  state.activeTab = "map";
  state.walk = null;
  codeSheet.close();
  hideSideSheet();
  waysIn.hide();
}

function syncSessionState() {
  const toolbarEl = document.getElementById("toolbar");
  if (toolbarEl) toolbarEl.classList.toggle("hidden", !state.opened);
  const nameEl = document.getElementById("workspace-name");
  if (nameEl) nameEl.textContent = state.opened ? state.workspaceName : "Projects";
  for (const btn of document.querySelectorAll(".tab-btn[data-tab]")) {
    btn.classList.toggle("active", btn.dataset.tab === state.activeTab);
    btn.disabled = !state.opened;
  }
}

// Instantiate views
const welcomeEl = document.getElementById("welcome-view");
const waysEl = document.getElementById("ways-in-overlay");
const sideSheetEl = document.getElementById("side-sheet");
const codeSheetEl = document.getElementById("code-sheet");
const modalBackdropEl = document.getElementById("modal-backdrop");
const canvasEl = document.getElementById("scene-canvas");
const headlineTitleEl = document.getElementById("canvas-headline-title");
const headlineSubEl = document.getElementById("canvas-headline-sub");

function hideSideSheet() {
  sideSheetEl.classList.add("hidden");
}

const sceneCtrl = new SceneCanvasController(canvasEl, {
  getSystemMode,
  onFrame: (frame) => {
    if (headlineTitleEl) headlineTitleEl.textContent = frame.headline || "";
    if (headlineSubEl) {
      const st = frame.stats || {};
      headlineSubEl.textContent =
        st.blocks > 0
          ? `${st.layout} · ${st.grounds} parts · ${st.blocks} blocks${st.bridges ? ` · ${st.bridges} bridges` : ""}`
          : "";
    }
  },
  onHitClick: (hit) => {
    playSound("select");
    if (hit.kind === "block") {
      codeSheet.open(hit.file, hit.line || 1);
    } else if (hit.kind === "bridge") {
      startBridgeWalk(hit);
    } else if (hit.kind === "quiz_choice") {
      quizSheet.pickChoice(hit.choice_index);
    } else if (hit.kind === "screen") {
      codeSheet.open(hit.file, 1);
    }
  },
});

const codeSheet = new CodeSheet(codeSheetEl, {
  onClose: () => {
    sceneCtrl.sendInput({ kind: "clear_selection" });
  },
});

const storySheet = new StorySheet(sideSheetEl, {
  onFocusFiles: (files) => sceneCtrl.sendInput({ kind: "set_story_files", files }),
  onOpenFile: (path, line) => codeSheet.open(path, line),
  onClose: () => setTab("map"),
});

const quizSheet = new QuizSheet(sideSheetEl, {
  onSyncBadges: (quiz_badges) => sceneCtrl.sendInput({ kind: "set_quiz_badges", quiz_badges }),
  onOpenFile: (path, line) => codeSheet.open(path, line),
  onClose: () => setTab("map"),
});

const changesSheet = new ChangesSheet(sideSheetEl, {
  onSyncChanges: (changes) => sceneCtrl.sendInput({ kind: "set_changes", changes }),
  onStartWalk: (walk) => startWalk(walk),
  onOpenFile: (path, line) => codeSheet.open(path, line),
  onClose: () => setTab("map"),
});

const explainSheet = new ExplainAndLightsSheet(sideSheetEl, {
  onSetLayout: (layout) => sceneCtrl.sendInput({ kind: "set_layout", layout }),
  onSetLights: (lights) => sceneCtrl.sendInput({ kind: "set_lights", lights }),
  onOpenFile: (path, line) => codeSheet.open(path, line),
  onClose: () => hideSideSheet(),
});

const searchModal = new SearchModal(modalBackdropEl, {
  onOpenFile: (path, line) => codeSheet.open(path, line),
});

const settingsModal = new SettingsModal(modalBackdropEl, {
  getSystemMode,
  onThemeChanged: (data) => {
    state.settingsData = data;
    if (state.opened) sceneCtrl.refresh();
    else welcomeView.render();
  },
});

const folderBrowser = new FolderBrowserModal(modalBackdropEl, {
  onOpenProject: (path) => openProject(path),
});

const welcomeView = new WelcomeView(welcomeEl, {
  getSystemMode,
  onOpenProject: (path) => openProject(path),
  onPickFolder: () => pickFolder(),
});

const waysIn = new WaysInView(waysEl, {
  onExplain: () => explainSheet.openExplain(),
  onChanges: () => setTab("changes"),
  onDismiss: (next) => {
    sceneCtrl.sendInput({ kind: "set_pack_files", files: [] });
    if (next === "story") setTab("story");
  },
  onPackHighlight: (files) => sceneCtrl.sendInput({ kind: "set_pack_files", files }),
  onOpenFile: (path, line) => codeSheet.open(path, line),
});

// Flow walkthrough ("See what happens")
function startBridgeWalk(hit) {
  startWalk({
    active: true,
    title: `${hit.method} ${hit.path}`,
    current: 0,
    bridge_index: hit.index,
    stops: [
      { file: hit.from_file, symbol: null, line: hit.from_line || 1, note: "Sends request" },
      { file: hit.to_file, symbol: null, line: hit.to_line || 1, note: "Answers request" },
    ],
  });
}

function startWalk(walk) {
  state.walk = walk;
  sceneCtrl.sendInput({ kind: "set_walk", walk });
  renderWalkBar();
  const stop = walk.stops[walk.current];
  if (stop) codeSheet.open(stop.file, stop.line || 1);
}

function stepWalk(delta) {
  if (!state.walk || !state.walk.active) return;
  const next = state.walk.current + delta;
  if (next < 0 || next >= state.walk.stops.length) {
    stopWalk();
    return;
  }
  state.walk.current = next;
  playSound("walk_step");
  sceneCtrl.sendInput({ kind: "set_walk", walk: state.walk });
  renderWalkBar();
  const stop = state.walk.stops[next];
  if (stop) codeSheet.open(stop.file, stop.line || 1);
}

function stopWalk() {
  state.walk = null;
  playSound("walk_done");
  sceneCtrl.sendInput({ kind: "set_walk", walk: null });
  renderWalkBar();
}

function renderWalkBar() {
  const bar = document.getElementById("canvas-action-bar");
  if (!bar) return;
  if (state.walk && state.walk.active) {
    const cur = state.walk.current + 1;
    const total = state.walk.stops.length;
    bar.innerHTML = `
      <span class="glass-pill active">${state.walk.title} · Step ${cur}/${total}</span>
      <button class="quiet-pill" id="walk-back">← Back</button>
      <button class="main-pill" id="walk-next">${cur === total ? "Done ✓" : "Next →"}</button>
      <button class="quiet-pill" id="walk-stop">Esc</button>
    `;
    bar.querySelector("#walk-back").onclick = () => stepWalk(-1);
    bar.querySelector("#walk-next").onclick = () => stepWalk(1);
    bar.querySelector("#walk-stop").onclick = () => stopWalk();
    return;
  }

  bar.innerHTML = `
    <button class="glass-pill" id="act-explain">Explain &amp; Layouts</button>
    <button class="glass-pill" id="act-lights">Lights On</button>
    <button class="glass-pill" id="act-catchup">Catch-Up</button>
    <button class="quiet-pill" id="act-reset">Reset view <span class="kbd">R</span></button>
  `;
  bar.querySelector("#act-explain").onclick = () => {
    playSound("view");
    explainSheet.openExplain();
  };
  bar.querySelector("#act-lights").onclick = () => {
    playSound("view");
    explainSheet.openLights();
  };
  bar.querySelector("#act-catchup").onclick = () => {
    playSound("view");
    explainSheet.openCatchUp();
  };
  bar.querySelector("#act-reset").onclick = () => {
    playSound("press");
    sceneCtrl.sendInput({ kind: "reset_camera" });
  };
}

function setTab(tab) {
  if (!state.opened) return;
  state.activeTab = tab;
  playSound("view");
  syncSessionState();
  waysIn.hide();
  sceneCtrl.sendInput({ kind: "set_tab", tab });

  if (tab === "map") {
    hideSideSheet();
  } else if (tab === "story") {
    storySheet.open();
  } else if (tab === "quiz") {
    quizSheet.open(1);
  } else if (tab === "changes") {
    changesSheet.open("");
  }
}

async function openProject(path) {
  const res = await fetch("/api/project/open", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ path }),
  });
  if (!res.ok) return;
  const data = await res.json();
  resetWorkspaceState();
  state.opened = true;
  state.workspaceName = data.workspace || path.split("/").pop();
  welcomeView.stopSpin();
  welcomeEl.classList.add("hidden");
  syncSessionState();
  renderWalkBar();
  await sceneCtrl.refresh();
  sceneCtrl.startPulse();
  waysIn.show(state.workspaceName);
  playSound("ready");
}

async function pickFolder() {
  try {
    const res = await fetch("/api/project/pick", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ open: true }),
    });
    if (res.ok) {
      const data = await res.json();
      if (data.status === "opened" && data.path) {
        await loadCurrentWorkspace(true);
        return;
      }
      if (data.status === "cancelled") return;
    }
  } catch (_) {}
  folderBrowser.open("");
}

function showWelcome() {
  playSound("view");
  sceneCtrl.stopPulse();
  hideSideSheet();
  codeSheet.close();
  waysIn.hide();
  state.opened = false;
  syncSessionState();
  welcomeEl.classList.remove("hidden");
  welcomeView.render();
}

async function loadCurrentWorkspace(showWays = false) {
  const res = await fetch("/api/graph");
  if (!res.ok) return;
  const data = await res.json();
  if (data.opened) {
    state.opened = true;
    state.workspaceName = data.workspace || "Project";
    welcomeView.stopSpin();
    welcomeEl.classList.add("hidden");
    syncSessionState();
    renderWalkBar();
    await sceneCtrl.refresh();
    sceneCtrl.startPulse();
    if (showWays) waysIn.show(state.workspaceName);
  } else {
    state.opened = false;
    syncSessionState();
    welcomeEl.classList.remove("hidden");
    await welcomeView.render();
  }
}

// Toolbar popovers (Project Switcher & Theme Quick Popover)
async function toggleProjectSwitcher() {
  const pop = document.getElementById("switcher-popover");
  if (!pop.classList.contains("hidden")) {
    pop.classList.add("hidden");
    return;
  }
  document.getElementById("theme-popover").classList.add("hidden");
  const res = await fetch("/api/projects");
  const data = res.ok ? await res.json() : { recent: [] };
  pop.style.left = "110px";
  pop.innerHTML = `
    <button class="menu-item" id="sw-open-folder"><strong>+ Open folder…</strong></button>
    <div style="height:1px;background:var(--border-subtle);margin:4px 0"></div>
    ${(data.recent || [])
      .map(
        (p) =>
          `<button class="menu-item sw-proj" data-path="${p.path}"><span>${p.name}</span><span class="mono" style="font-size:10.5px;color:var(--text-muted)">${p.path.split("/").slice(-2).join("/")}</span></button>`
      )
      .join("")}
  `;
  pop.classList.remove("hidden");
  pop.querySelector("#sw-open-folder").onclick = () => {
    pop.classList.add("hidden");
    pickFolder();
  };
  for (const b of pop.querySelectorAll(".sw-proj")) {
    b.onclick = () => {
      pop.classList.add("hidden");
      openProject(b.dataset.path);
    };
  }
}

function toggleThemePopover() {
  const pop = document.getElementById("theme-popover");
  if (!pop.classList.contains("hidden")) {
    pop.classList.add("hidden");
    return;
  }
  document.getElementById("switcher-popover").classList.add("hidden");
  const themes = state.settingsData?.themes || [];
  const activeId = JSON.stringify(state.settingsData?.active_theme?.id);
  pop.style.right = "16px";
  pop.innerHTML = themes
    .map(
      (t) => `
      <button class="menu-item tp-pick ${JSON.stringify(t.id) === activeId ? "active" : ""}" data-id='${JSON.stringify(t.id)}' data-mode="${t.mode}">
        <span>${t.name}</span>
        <span class="swatch-dot" style="background:${t.swatch?.bar || "#6ba8eb"}"></span>
      </button>`
    )
    .join("");
  pop.classList.remove("hidden");
  for (const btn of pop.querySelectorAll(".tp-pick")) {
    btn.onclick = async () => {
      pop.classList.add("hidden");
      playSound("select");
      await settingsModal.update({ select_theme: JSON.parse(btn.dataset.id), mode: btn.dataset.mode });
    };
  }
}

// Live SSE stream (/api/events) for agent trail badges & rescan updates
function connectEvents() {
  if (typeof EventSource === "undefined") return;
  const es = new EventSource("/api/events");
  state.eventSource = es;
  es.addEventListener("trail", (ev) => {
    try {
      const payload = JSON.parse(ev.data);
      const badges = (payload.events || [])
        .filter((e) => e.path)
        .slice(0, 6)
        .map((e) => ({ file: e.path, agent: e.agent, action: e.action }));
      if (state.opened && badges.length > 0) {
        sceneCtrl.sendInput({ kind: "set_agent_badges", agent_badges: badges });
      }
    } catch (_) {}
  });
  es.addEventListener("revision", () => {
    if (state.opened) sceneCtrl.refresh();
  });
}

// Bind Toolbar & Global Keyboard Shortcuts
document.getElementById("brand-home").onclick = () => showWelcome();
document.getElementById("workspace-switcher").onclick = () => toggleProjectSwitcher();
document.getElementById("open-project").onclick = () => pickFolder();
document.getElementById("btn-search").onclick = () => {
  playSound("press");
  searchModal.open();
};
document.getElementById("btn-theme").onclick = () => {
  playSound("press");
  toggleThemePopover();
};
document.getElementById("btn-settings").onclick = () => {
  playSound("press");
  settingsModal.open("general");
};

for (const btn of document.querySelectorAll(".tab-btn[data-tab]")) {
  btn.onclick = () => setTab(btn.dataset.tab);
}

window.addEventListener("click", (e) => {
  if (!e.target.closest("#switcher-popover") && !e.target.closest("#workspace-switcher")) {
    document.getElementById("switcher-popover").classList.add("hidden");
  }
  if (!e.target.closest("#theme-popover") && !e.target.closest("#btn-theme")) {
    document.getElementById("theme-popover").classList.add("hidden");
  }
});

window.addEventListener("keydown", (e) => {
  const mod = e.metaKey || e.ctrlKey;
  if (mod && e.key.toLowerCase() === "k") {
    e.preventDefault();
    searchModal.open();
    return;
  }
  if (mod && e.key === ",") {
    e.preventDefault();
    settingsModal.open("general");
    return;
  }
  if (e.key === "Escape") {
    modalBackdropEl.classList.add("hidden");
    if (state.walk?.active) stopWalk();
    else codeSheet.close();
    return;
  }
  if (e.target.tagName === "INPUT" || e.target.tagName === "TEXTAREA") return;
  if (e.key === "r" || e.key === "R") {
    sceneCtrl.sendInput({ kind: "reset_camera" });
  } else if (e.key === "p" || e.key === "P") {
    codeSheet.togglePin();
  } else if (e.key === "ArrowRight") {
    if (state.walk?.active) stepWalk(1);
    else if (state.activeTab === "story") storySheet.next();
  } else if (e.key === "ArrowLeft") {
    if (state.walk?.active) stepWalk(-1);
    else if (state.activeTab === "story") storySheet.back();
  } else if (e.key === "1") setTab("map");
  else if (e.key === "2") setTab("story");
  else if (e.key === "3") setTab("quiz");
  else if (e.key === "4") setTab("changes");
});

// Boot sequence
async function boot() {
  try {
    const setRes = await fetch(`/api/settings?system=${encodeURIComponent(getSystemMode())}`);
    if (setRes.ok) {
      state.settingsData = await setRes.json();
      applyThemeTokens(state.settingsData.active_theme);
      const s = state.settingsData.settings || {};
      document.documentElement.classList.toggle("less-motion", Boolean(s.less_motion));
      configureSound(s.sounds !== false, s.sound_loudness || "quiet");
    }
    await loadCurrentWorkspace(false);
    connectEvents();
  } finally {
    dismissLoadingScreen();
  }
}

boot();
