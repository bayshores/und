// The welcome window: pick a project folder, or one opened before.
// `invoke` asks the Rust side of the app (crates/app/src/main.rs) to do
// something and waits for its answer.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const choose = document.getElementById("choose");
const status = document.getElementById("status");
const recent = document.getElementById("recent");
const recentList = document.getElementById("recent-list");
const progress = document.getElementById("progress");
const progressDone = document.getElementById("progress-done");

/** The project being opened, for the progress line. */
let opening = null;

/** The last part of a folder path: the project's own name. */
function nameOf(folder) {
  const parts = folder.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? folder;
}

/** The folder a project folder is in. A home folder is shortened to `~`. */
function parentOf(folder) {
  const cut = Math.max(folder.lastIndexOf("/"), folder.lastIndexOf("\\"));
  const parent = cut > 0 ? folder.slice(0, cut) : "";
  return parent.replace(/^\/(Users|home)\/[^/]+/, "~");
}

function setBusy(busy) {
  for (const button of document.querySelectorAll("button")) button.disabled = busy;
}

function say(text, isProblem = false) {
  status.textContent = text;
  // A long message is cut to two lines; the whole of it shows on hover.
  status.title = text;
  status.className = isProblem ? "problem" : "";
}

/** Fill the thin line to `share`, from 0 to 1. `null` hides it, but keeps
    its place, so the list under it does not move. */
function showShare(share) {
  progress.style.visibility = share === null ? "hidden" : "visible";
  progressDone.style.width = `${Math.round((share ?? 0) * 100)}%`;
}

// While a project opens, the app says how far it has come
// (`ScanProgress` in crates/core/src/scan.rs).
listen("scan-progress", ({ payload }) => {
  if (!opening) return;
  const name = nameOf(opening);
  if (payload.step === "reading") {
    const { done, total } = payload;
    say(total > 0 ? `Reading ${name}: ${done.toLocaleString()} of ${total.toLocaleString()} files of code` : `Reading ${name}`);
    showShare(total > 0 ? done / total : 0);
  } else if (payload.step === "linking") {
    say(`Finding what uses what in ${name}`);
    showShare(1);
  } else if (payload.step === "saving") {
    say("Saving the map");
    showShare(1);
  }
}).catch(() => {});

async function open(folder) {
  setBusy(true);
  opening = folder;
  say(`Opening ${nameOf(folder)}`);
  showShare(0);
  try {
    // On success the app shows the map and closes this window.
    await invoke("open_project", { folder });
  } catch (problem) {
    opening = null;
    setBusy(false);
    showShare(null);
    say(String(problem), true);
  }
}

choose.addEventListener("click", async () => {
  setBusy(true);
  const folder = await invoke("choose_folder").catch(() => null);
  setBusy(false);
  if (folder) open(folder);
});

invoke("recent_projects")
  .then((folders) => {
    for (const folder of folders) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "project";
      const name = document.createElement("span");
      name.className = "project-name";
      name.textContent = nameOf(folder);
      const path = document.createElement("span");
      path.className = "project-path";
      path.textContent = parentOf(folder);
      // The whole address shows when the pointer rests on the row.
      button.title = folder;
      button.append(name, path);
      button.addEventListener("click", () => open(folder));
      const item = document.createElement("li");
      item.append(button);
      recentList.append(item);
    }
    recent.hidden = folders.length === 0;
  })
  .catch(() => {});
