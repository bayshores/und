// The panel while "Changes" is on: which files differ from a commit,
// which other files use the changed code, and which tests to run.

import { useEffect, useState } from "preact/hooks";
import type { AffectedFile, ChangedFile, ChangedSymbol, ImpactAnswer } from "./api";
import { dirOf, DockHead, Group, nameOf } from "./Dock";

interface Props {
  /** The commit everything is compared with, e.g. `HEAD`. */
  since: string;
  /** `null` while the server is working. */
  answer: ImpactAnswer | null;
  onCompare: (since: string) => void;
  onStop: () => void;
  /** Go to wherever a file is drawn, and select it. */
  onGoTo: (id: string) => void;
}

const STATUS_WORDS: Record<ChangedFile["status"], string> = {
  added: "new",
  modified: "edited",
  deleted: "deleted",
  renamed: "renamed",
};

const COMMIT_HELP =
  "A commit is a saved version of the project in git. HEAD is your last commit, so it shows the work you have not committed yet. HEAD~1 is the commit before that one.";

const SHOWN_NAMES = 5;

/** "save, flush and 3 more" */
function names(symbols: ChangedSymbol[]): string {
  const shown = symbols.slice(0, SHOWN_NAMES).map((symbol) => symbol.name);
  const rest = symbols.length - shown.length;
  return shown.join(", ") + (rest > 0 ? ` and ${rest} more` : "");
}

function changedNote(file: ChangedFile): string | null {
  if (file.status === "deleted") return null;
  if (!file.in_map) return "Not on the map";
  if (file.status === "added") return null;
  if (file.symbols.length === 0) return "Outside its functions and classes";
  return names(file.symbols);
}

function affectedNote(file: AffectedFile): string | null {
  if (file.uses.length > 0) {
    const who = file.symbols.length > 0 ? names(file.symbols) : "This file";
    return `${who} ${file.symbols.length > 1 ? "use" : "uses"} ${names(file.uses)}`;
  }
  if (file.imports.length > 0) return `Imports ${file.imports.map(nameOf).join(", ")}`;
  return null;
}

/** The name of a file with its folder beside it. */
function FileName({ path }: { path: string }) {
  return (
    <span class="row-main">
      <span class="row-name">{nameOf(path)}</span>
      <span class="row-dir">{dirOf(path)}</span>
    </span>
  );
}

export function ChangesPanel({ since, answer, onCompare, onStop, onGoTo }: Props) {
  // Your last commit (HEAD) is the usual choice, so the box shows it in
  // words instead of git's name for it.
  const [draft, setDraft] = useState(since === "HEAD" ? "" : since);
  useEffect(() => setDraft(since), [since]);

  const failed = answer && "error" in answer ? answer.error : null;
  const impact = answer && !("error" in answer) ? answer : null;

  return (
    <div class="dock-pane">
      <DockHead title="Changes" note={answer ? undefined : "Loading…"} closeLabel="Hide the changes" onClose={onStop} />
      <form
        class="compare"
        onSubmit={(event) => {
          event.preventDefault();
          onCompare(draft.trim() || "HEAD");
        }}
      >
        <label for="since" title={COMMIT_HELP}>
          Since commit
        </label>
        <input
          id="since"
          value={draft}
          placeholder="your last commit"
          title={COMMIT_HELP}
          spellcheck={false}
          autocomplete="off"
          onInput={(event) => setDraft((event.target as HTMLInputElement).value)}
        />
        <button type="submit" class="btn">
          Compare
        </button>
      </form>

      {failed && (
        <p class="dock-text problem" role="alert">
          {/* The program writes its errors for the terminal, in lower case
              and with no period. Here they are shown as a sentence. */}
          {failed.charAt(0).toUpperCase() + failed.slice(1) + (/[.!?]$/.test(failed) ? "" : ".")}
        </p>
      )}
      {impact && impact.changed.length === 0 && <p class="dock-text">Nothing differs from {impact.since}.</p>}

      {impact && impact.changed.length > 0 && (
        <>
          <Group title="Changed" count={impact.changed.length}>
            <ul class="rows">
              {impact.changed.map((file) => {
                const note = changedNote(file);
                const body = (
                  <>
                    <FileName path={file.path} />
                    <span class={`row-note status-${file.status}`}>{STATUS_WORDS[file.status]}</span>
                    {note && <span class="row-more">{note}</span>}
                  </>
                );
                return (
                  <li key={file.path}>
                    {file.in_map ? (
                      <button type="button" class="row" onClick={() => onGoTo(file.path)}>
                        {body}
                      </button>
                    ) : (
                      <div class="row row-still">{body}</div>
                    )}
                  </li>
                );
              })}
            </ul>
          </Group>

          <Group
            title="Uses changed code"
            help="These files did not change. They can still break, because code they use changed."
            count={impact.affected.length}
          >
            <ul class="rows">
              {impact.affected.map((file) => {
                const note = affectedNote(file);
                return (
                  <li key={file.path}>
                    <button type="button" class="row" onClick={() => onGoTo(file.path)}>
                      <FileName path={file.path} />
                      {note && <span class="row-more">{note}</span>}
                    </button>
                  </li>
                );
              })}
            </ul>
          </Group>

          {impact.tests.length > 0 && (
            <Group title="Tests to run" help="These test files check the code that changed." count={impact.tests.length}>
              <ul class="rows">
                {impact.tests.map((path) => (
                  <li key={path}>
                    <button type="button" class="row" onClick={() => onGoTo(path)}>
                      <FileName path={path} />
                    </button>
                  </li>
                ))}
              </ul>
            </Group>
          )}
        </>
      )}
    </div>
  );
}
