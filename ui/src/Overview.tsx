// The first page of a project: what it is, its parts, and where each of
// its programs starts, with the tour one click away. It answers "what is
// this, and where do I begin?" before the map shows a single box.

import { useEffect, useRef, useState } from "preact/hooks";
import { api, type Overview as Data } from "./api";
import { useLate } from "./late";
import { count } from "./words";

interface Props {
  name: string;
  /** Open a part's view on the map. */
  onOpenPart: (viewId: string) => void;
  /** Show a file on the map, selected. */
  onShowFile: (viewId: string, id: string) => void;
  onTour: () => void;
  onMap: () => void;
  /** Goes up with each new scan, so the page is fetched again. */
  scan: string | null;
}

/** About 20 seconds to read a stop and look at the map. */
function tourLength(stops: number): string {
  const minutes = Math.max(1, Math.round((stops * 20) / 60));
  return `${count(stops, "stop")}, about ${count(minutes, "minute")}`;
}

/** The folder of a path, ending in `/`, or "" at the top. */
function folderOf(path: string): string {
  const at = path.lastIndexOf("/");
  return at < 0 ? "" : path.slice(0, at + 1);
}

export function Overview({ name, onOpenPart, onShowFile, onTour, onMap, scan }: Props) {
  const [data, setData] = useState<Data | null>(null);
  const [stops, setStops] = useState<number | null>(null);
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
    api
      .tour()
      .then((tour) => open.current && setStops(tour?.steps.length ?? 0))
      .catch(() => {});
  }, [scan]);

  // Placeholder lines in the page's own layout, only when loading takes
  // a moment.
  const waiting = useLate(!data && !failed);
  const programs = data?.parts.filter((part) => part.program) ?? [];
  const others = data?.parts.filter((part) => !part.program) ?? [];

  return (
    <article class="overview" aria-labelledby="overview-name">
      <h1 id="overview-name">{name || (waiting && <span class="overview-ghost is-name" />)}</h1>
      {failed && <p class="overview-faint">This page could not be loaded. The map still works.</p>}
      {waiting && (
        <div class="overview-waiting" role="status" aria-label="Loading">
          <span class="overview-ghost" style={{ width: "94%" }} />
          <span class="overview-ghost" style={{ width: "88%" }} />
          <span class="overview-ghost" style={{ width: "52%" }} />
          <span class="overview-ghost is-gap" style={{ width: "22%" }} />
          <span class="overview-ghost" style={{ width: "100%" }} />
          <span class="overview-ghost" style={{ width: "100%" }} />
          <span class="overview-ghost" style={{ width: "100%" }} />
        </div>
      )}
      {data && (
        <>
          {data.about ? (
            <>
              <p class="overview-about">{data.about}</p>
              {data.about_from && <p class="overview-faint">From {data.about_from}</p>}
              <p class="overview-summary">{data.summary}</p>
            </>
          ) : (
            <p class="overview-about">{data.summary}</p>
          )}

          <div class="overview-actions">
            <button type="button" class="btn accent" onClick={onTour} disabled={stops === 0}>
              Take the tour
            </button>
            {stops !== null && stops > 0 && <span class="overview-faint">{tourLength(stops)}</span>}
            <button type="button" class="btn" onClick={onMap}>
              Open the map
            </button>
          </div>

          <h2>Its parts</h2>
          <ul class="overview-rows">
            {programs.map((part) => (
              <li key={part.id}>
                <button type="button" onClick={() => onOpenPart(part.id)}>
                  <span class="overview-name">{part.name}</span>
                  <span class="overview-path">{part.folder}</span>
                  <span class="overview-count">{count(part.files, "file")}</span>
                  <span class="overview-line">{part.line}</span>
                </button>
              </li>
            ))}
          </ul>
          {others.length > 0 && (
            <p class="overview-also">
              <span>Beside {programs.length === 1 ? "it" : "them"}:</span>
              {others.map((part) => (
                <button key={part.id} type="button" title={part.line} onClick={() => onOpenPart(part.id)}>
                  {part.name} <span class="overview-count">{part.files}</span>
                </button>
              ))}
            </p>
          )}

          {data.starts.length > 0 && (
            <>
              <h2>Where it starts</h2>
              <ul class="overview-rows overview-starts">
                {data.starts.map((start, at) => (
                  <li key={start.id}>
                    <button type="button" onClick={() => onShowFile(start.view, start.id)}>
                      {/* A part that starts in two places is named once. */}
                      <span class="overview-name">{data.starts[at - 1]?.part === start.part ? "" : start.part}</span>
                      <span class="overview-file">
                        <span class="overview-path">{folderOf(start.id)}</span>
                        {start.name}
                      </span>
                      <span class="overview-line">{start.about ?? ""}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}

        </>
      )}
    </article>
  );
}
