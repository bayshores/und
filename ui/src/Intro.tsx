// The first steps of a project, one idea per screen: what it is, its
// parts, and where each of its programs starts. They are the first stops
// of the tour (the ones with a `page`), shown as whole pages before the
// map. "See it on the map" goes on to the tour's stops on the map.

import { useEffect, useRef, useState } from "preact/hooks";
import { api, type Overview as Data, type OverviewStart, type Tour } from "./api";
import { Coded } from "./Coded";
import { StepBar } from "./StepBar";
import { useLate } from "./late";
import { count } from "./words";

interface Props {
  /** The project's name. Empty until the server has said it. */
  name: string;
  tour: Tour | null;
  /** The step shown, counted from 1, like the tour's stops. */
  step: number;
  /** Goes up with each new scan, so the page is fetched again. */
  scan: string | null;
  /** Go to a step of the tour: a page, or a stop on the map. */
  onStep: (step: number) => void;
  onSkip: () => void;
}

/** About 20 seconds a stop, to read it and look at the map. */
function minutes(stops: number): string {
  return `about ${count(Math.max(1, Math.round((stops * 20) / 60)), "minute")}`;
}

/** The folder of a path, ending in `/`, or "" at the top. */
function folderOf(path: string): string {
  const at = path.lastIndexOf("/");
  return at < 0 ? "" : path.slice(0, at + 1);
}

/** The starts of each program together, in the order they come. */
function groupByPart(starts: OverviewStart[]): [string, OverviewStart[]][] {
  const groups: [string, OverviewStart[]][] = [];
  for (const start of starts) {
    const last = groups[groups.length - 1];
    if (last && last[0] === start.part) last[1].push(start);
    else groups.push([start.part, [start]]);
  }
  return groups;
}

/** Placeholder lines, shown only when the page takes a moment to load. */
function Waiting() {
  return (
    <div class="intro-waiting" role="status" aria-label="Loading">
      {["70%", "94%", "88%", "52%"].map((width) => (
        <span key={width} class="intro-ghost" style={{ width }} />
      ))}
    </div>
  );
}

export function Intro({ name, tour, step, scan, onStep, onSkip }: Props) {
  const [data, setData] = useState<Data | null>(null);
  const [failed, setFailed] = useState(false);

  // Fetched once, and again after a new scan. The first time the scan
  // becomes known is not a new scan.
  const fetchedFor = useRef<string | null | undefined>(undefined);
  // Answers that arrive after the page is closed are dropped.
  const open = useRef(true);
  useEffect(
    () => () => {
      open.current = false;
    },
    [],
  );
  useEffect(() => {
    const before = fetchedFor.current;
    fetchedFor.current = scan;
    if (before !== undefined && (before === null || before === scan)) return;
    api
      .overview()
      .then((loaded) => open.current && setData(loaded))
      .catch(() => open.current && setFailed(true));
  }, [scan]);

  // Each step starts at the top of the page, with the keyboard on Next, so
  // Enter or Space goes on, also from the last page into the map.
  const page = useRef<HTMLElement>(null);
  const onward = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    page.current?.closest(".intro-page")?.scrollTo({ top: 0 });
    onward.current?.focus({ preventScroll: true });
  }, [step, tour]);

  const waiting = useLate(!data && !failed);
  const total = tour?.steps.length ?? 0;
  // A tour an AI reworded has no pages: the first page is then the only
  // one, and Next starts the tour on the map.
  const pages = tour?.steps.filter((one) => one.page).length ?? 0;
  const kind = tour?.steps[step - 1]?.page ?? "about";
  const lastPage = pages === 0 || step >= pages;
  const next = pages === 0 ? 1 : step + 1;

  const programs = data?.parts.filter((part) => part.program) ?? [];
  const others = data?.parts.filter((part) => !part.program) ?? [];

  return (
    <article class="intro" ref={page} aria-labelledby="intro-title">
      {pages > 0 && (
        <header class="intro-head">
          <ol class="tour-steps intro-steps">
            {tour!.steps.map((one, index) => (
              <li key={index}>
                <button
                  type="button"
                  class={index < step ? "tour-step is-done" : "tour-step"}
                  aria-label={`Step ${index + 1}: ${one.title}`}
                  aria-current={index + 1 === step ? "step" : undefined}
                  title={`${index + 1}. ${one.title}`}
                  onClick={() => onStep(index + 1)}
                />
              </li>
            ))}
          </ol>
          <div class="intro-meta">
            <span>
              Step {step} of {total}, {minutes(total)}
            </span>
            <button type="button" class="btn ghost intro-skip" onClick={onSkip}>
              Skip to the map
            </button>
          </div>
        </header>
      )}

      {/* The key makes a fresh element per step, which replays the short arrival animation. */}
      <div class="intro-body" key={step}>
        {kind === "about" && (
          <>
            <h1 id="intro-title">{name ? `What ${name} is` : "What this project is"}</h1>
            {failed && <p class="intro-muted">This page could not be loaded. The map still works.</p>}
            {waiting && <Waiting />}
            {data &&
              (data.about ? (
                <>
                  <p>
                    <Coded text={data.about} />
                  </p>
                  {data.about_from && <p class="intro-source">From {data.about_from}</p>}
                  <p class="intro-muted">{data.summary}</p>
                </>
              ) : (
                <p>{data.summary}</p>
              ))}
          </>
        )}

        {kind === "parts" && (
          <>
            <h1 id="intro-title">Its parts</h1>
            {waiting && <Waiting />}
            {data && (
              <>
                <p class="intro-muted">
                  {programs.length === 1
                    ? `${name || "The project"} is one program.`
                    : `${name || "The project"} is made of ${programs.length} programs.`}{" "}
                  On the map, each part is a box you can open.
                </p>
                <ul class="intro-list">
                  {programs.map((part) => (
                    <li key={part.id}>
                      <div class="intro-row">
                        <span class="intro-name">{part.name}</span>
                        {part.folder && <span class="intro-path">{part.folder}</span>}
                        <span class="intro-count">{count(part.files, "file")}</span>
                      </div>
                      <p class="intro-line">
                        <Coded text={part.line} />
                      </p>
                    </li>
                  ))}
                </ul>
                {others.length > 0 && (
                  <p class="intro-muted">
                    Beside {programs.length === 1 ? "it" : "them"}:{" "}
                    {others.map((part, at) => (
                      <span key={part.id}>
                        {at > 0 && (at === others.length - 1 ? " and " : ", ")}
                        <span class="intro-plain">{part.name}</span> ({count(part.files, "file")})
                      </span>
                    ))}
                    .
                  </p>
                )}
              </>
            )}
          </>
        )}

        {kind === "starts" && (
          <>
            <h1 id="intro-title">Where it starts</h1>
            {waiting && <Waiting />}
            {data && (
              <>
                <p class="intro-muted">A start is a good first file to read: the rest of the program is reached from there.</p>
                <ul class="intro-list">
                  {/* A program that starts in two places is named once, with both files under it. */}
                  {groupByPart(data.starts).map(([part, starts]) => (
                    <li key={part}>
                      <div class="intro-name">{part}</div>
                      {starts.map((start) => (
                        <div key={start.id} class="intro-start">
                          <div class="intro-file">
                            <span class="intro-path">{folderOf(start.id)}</span>
                            {start.name}
                          </div>
                          {start.about && (
                            <p class="intro-line">
                              <Coded text={start.about} />
                            </p>
                          )}
                        </div>
                      ))}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </>
        )}
      </div>

      {/* The same bar as the tour on the map, in the same place: Next is
          always at the bottom right of the window. */}
      <StepBar
        wide
        extra={
          pages === 0 ? (
            <button type="button" class="btn" onClick={onSkip}>
              Open the map
            </button>
          ) : (
            lastPage && <span class="step-bar-hint">Next: the rest of the tour, on the map</span>
          )
        }
        back={{ disabled: step <= 1 || pages === 0, title: "Previous step (←)", onClick: () => onStep(step - 1) }}
        next={{
          label: pages === 0 ? "Take the tour" : "Next",
          title: lastPage ? "Go on with the tour on the map (→)" : "Next step (→)",
          disabled: !tour || total === 0,
          onClick: () => onStep(next),
          ref: onward,
        }}
      />
    </article>
  );
}
