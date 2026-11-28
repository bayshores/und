// The welcome window: pick a project folder, or one opened before.
// `invoke` asks the Rust side of the app (crates/app/src/main.rs) to do
// something and waits for its answer.
const { invoke } = window.__TAURI__.core;

const choose = document.getElementById("choose");
const status = document.getElementById("status");
const recent = document.getElementById("recent");
const recentList = document.getElementById("recent-list");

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
  status.className = isProblem ? "problem" : "";
}

async function open(folder) {
  setBusy(true);
  say(`Reading ${nameOf(folder)}. A big project takes a few seconds.`);
  try {
    // On success the app shows the map and closes this window.
    await invoke("open_project", { folder });
  } catch (problem) {
    setBusy(false);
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
