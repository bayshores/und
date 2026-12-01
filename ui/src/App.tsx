// The whole screen: a top bar (where you are, search), the map, and the
// side panel. This file also keeps the address bar in step with what is
// shown, so the browser's Back button and shared links work.

import { useCallback, useEffect, useMemo, useRef, useState } from "preact/hooks";
import { api, saved, type ImpactAnswer, type NodeDetail, type Project, type Tour, type Trace, type View } from "./api";
import { marksFor } from "./changes";
import { ChangesPanel } from "./ChangesPanel";
import { MinusIcon, MoonIcon, PlusIcon, SunIcon } from "./Icons";
import { MapView, type MapTools } from "./MapView";
import { Intro } from "./Intro";
import { Panel } from "./Panel";
import { RehearsePanel } from "./RehearsePanel";
import { isTyping, Search } from "./Search";
import { TourPanel } from "./TourPanel";
import { useLate } from "./late";
import { readStorage, writeStorage } from "./storage";
import { count, kindName } from "./words";

const ROOT = "root";
/** Not a view of the map: the first steps of the tour, shown as whole
    pages (`Intro`). An empty address shows the first. */
const OVERVIEW = "overview";

/** Remembers, per project, that someone has been past the first steps:
    later visits open on the map. */
const seenKey = (project: Project) => `und-intro-seen:${project.root}`;

/** Files, functions and classes have details on the server. Layers,
    folders and groups of files are boxes of the map only. */
const isNode = (id: string) => !id.startsWith("layer:") && !id.startsWith("group:") && !id.startsWith("outside:");

/** What the address bar remembers: the view, and the selected thing in it. */
interface Route {
  view: string;
  selected: string | null;
  /** Set while changes are shown: the commit they are compared with. */
  since: string | null;
  /** Set during the guided tour: the stop being shown, counted from 1. */
  stop: number | null;
}

function readRoute(): Route {
  const params = new URLSearchParams(location.hash.slice(1));
  const stop = Number.parseInt(params.get("t") ?? "", 10);
  return {
    // An address without a view is one of the first steps (`#t=2`), or
    // the first one when it is empty. A selection without a view is on the
    // map's top view.
    view: params.get("v") || (params.has("s") || params.has("d") ? ROOT : OVERVIEW),
    selected: params.get("s"),
    since: params.get("d"),
    stop: stop >= 1 ? stop : null,
  };
}

function writeRoute(route: Route, replace: boolean) {
  const params = new URLSearchParams();
  if (route.view !== OVERVIEW) params.set("v", route.view);
  if (route.selected) params.set("s", route.selected);
  if (route.since) params.set("d", route.since);
  if (route.stop) params.set("t", String(route.stop));
  const hash = params.toString();
  const url = hash ? `#${hash}` : location.pathname + location.search;
  if (replace) history.replaceState(null, "", url);
  else history.pushState(null, "", url);
}

export function App() {
  const [route, setRoute] = useState<Route>(readRoute);
  const [project, setProject] = useState<Project | null>(null);
  const [view, setView] = useState<View | null>(null);
  const [detail, setDetail] = useState<NodeDetail | null>(null);
  /** The way from the start of the program to the selected thing. */
  const [trace, setTrace] = useState<Trace | null>(null);
  /** What changed since `route.since`. `null` while the server works. */
  const [impact, setImpact] = useState<ImpactAnswer | null>(null);
  const [tour, setTour] = useState<Tour | null>(null);
  /** The map's zoom controls, for the buttons in the status bar. */
  const mapTools = useRef<MapTools | null>(null);
  /** True while the Rehearse questions are shown. */
  const [rehearsing, setRehearsing] = useState(false);
  /** Goes up by one each time the user asks to compare again. */
  const [compareCount, setCompareCount] = useState(0);
  /** The server did not answer. */
  const [offline, setOffline] = useState(false);
  /** The address points at a view that is not in the graph (any more). */
  const [missing, setMissing] = useState(false);
  // Dark is the default. Light is used only after the user picks it.
  const [dark, setDark] = useState(() => readStorage("und-theme") !== "light");
  /** Also draw the links that a path of other links already explains. */
  const [allLinks, setAllLinks] = useState(false);

  const scan = project?.scanned_at ?? null;

  // The views that were fetched since the last scan. The map asks for the
  // views next to the one it shows, so that zooming into them does not wait.
  const views = useRef(new Map<string, View>());
  /** The details that were fetched since the last scan. The tour asks for
      those of the stops next to the one it shows. */
  const details = useRef(new Map<string, NodeDetail>());
  const viewsOf = useRef(scan);
  if (viewsOf.current !== scan) {
    viewsOf.current = scan;
    views.current.clear();
    details.current.clear();
  }
  const loadView = useCallback(async (id: string) => {
    // The first page is not a view of the map.
    if (id === OVERVIEW) return null;
    const kept = views.current.get(id);
    if (kept) return kept;
    const loaded = await api.view(id);
    if (loaded) views.current.set(id, loaded);
    return loaded;
  }, []);
  const loadDetail = useCallback(async (id: string) => {
    const kept = details.current.get(id);
    if (kept) return kept;
    const loaded = await api.node(id);
    if (loaded) details.current.set(id, loaded);
    return loaded;
  }, []);
  /** For the map: the same, and `null` when the server does not answer. */
  const peekView = useCallback((id: string) => loadView(id).catch(() => null), [loadView]);
  /** A view that was fetched already, or nothing. */
  const knownView = useCallback((id: string) => views.current.get(id), []);
  /** Fetch a view and every view on the way to it from the whole project.
      The map's trips pass through them. */
  const loadWay = useCallback(
    async (id: string) => {
      const found = await peekView(id);
      if (found) await Promise.all(found.breadcrumb.map((crumb) => peekView(crumb.id)));
      return found;
    },
    [peekView],
  );
  /** True when a view and every view on the way to it were fetched. */
  const knowsWay = (id: string) => {
    const found = views.current.get(id);
    return !!found && found.breadcrumb.every((crumb) => views.current.has(crumb.id));
  };
  /** Goes up by one with each stop asked for, so only the newest is shown. */
  const asked = useRef(0);

  /** Show another view or selection. Moving to another view adds a Back step. */
  const navigate = useCallback((next: Route, replace = false) => {
    writeRoute(next, replace);
    setRoute(next);
  }, []);

  // Back and Forward buttons, and addresses typed by hand.
  useEffect(() => {
    const onChange = () => setRoute(readRoute());
    addEventListener("popstate", onChange);
    addEventListener("hashchange", onChange);
    return () => {
      removeEventListener("popstate", onChange);
      removeEventListener("hashchange", onChange);
    };
  }, []);

  // Ask the server about the project now, and again every few seconds.
  // When a new scan has happened, `scan` changes and the map reloads.
  useEffect(() => {
    let alive = true;
    const load = () =>
      api
        .project()
        .then((info) => {
          if (!alive || !info) return;
          setOffline(false);
          setProject((old) => (old && old.scanned_at === info.scanned_at ? old : info));
        })
        .catch(() => alive && setOffline(true));
    load();
    // A saved copy of the map never changes, so it is not asked again.
    const timer = saved ? undefined : setInterval(() => !document.hidden && load(), 5000);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, []);

  const onOverview = route.view === OVERVIEW;

  // After a new scan (or new descriptions), the status bar says so for a
  // few seconds, so the change is not a silent jump. The first scan the
  // page learns of is not new.
  const [updated, setUpdated] = useState(false);
  const lastScan = useRef<string | null>(null);
  useEffect(() => {
    const before = lastScan.current;
    lastScan.current = scan;
    if (!before || !scan || before === scan) return;
    setUpdated(true);
    const timer = setTimeout(() => setUpdated(false), 4000);
    return () => clearTimeout(timer);
  }, [scan]);

  useEffect(() => {
    if (route.view === OVERVIEW) return;
    let alive = true;
    loadView(route.view)
      .then((loaded) => {
        if (!alive) return;
        setMissing(!loaded);
        if (!loaded) return;
        // A group can be named after another file after a new scan. The
        // server then answers with the group the file is in now.
        if (loaded.id !== route.view) {
          views.current.set(loaded.id, loaded);
          navigate({ ...route, view: loaded.id }, true);
          return;
        }
        setView(loaded);
      })
      .catch(() => alive && setOffline(true));
    return () => {
      alive = false;
    };
  }, [route.view, scan, loadView, navigate]);

  // Layers and folders are described by the map itself. Files, functions
  // and classes have more details on the server.
  useEffect(() => {
    const id = route.selected;
    if (!id || !isNode(id)) {
      setDetail(null);
      return;
    }
    let alive = true;
    // Details that were fetched ahead are shown at once.
    setDetail((old) => (old?.id === id ? old : (details.current.get(id) ?? null)));
    loadDetail(id)
      .then((loaded) => alive && setDetail(loaded))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [route.selected, scan, loadDetail]);

  // The way from the start of the program to the selected file, function
  // or class, with the boxes of this view it passes.
  const viewId = view?.id ?? null;
  useEffect(() => {
    const id = route.selected;
    if (!id || !viewId || !isNode(id)) {
      setTrace(null);
      return;
    }
    let alive = true;
    // The way to the last selected thing is not shown for this one.
    setTrace(null);
    api
      .route(id, viewId)
      .then((found) => alive && setTrace(found))
      .catch(() => alive && setTrace(null));
    return () => {
      alive = false;
    };
  }, [route.selected, viewId, scan]);

  // The server scans the project again before it answers, so the map is
  // reloaded afterward to match.
  useEffect(() => {
    setImpact(null);
    if (!route.since) return;
    let alive = true;
    api
      .impact(route.since)
      .then((answer) => {
        if (!alive) return;
        setImpact(answer ?? { error: "The und program is too old to show changes. Update it and try again." });
        return api.project().then((info) => alive && info && setProject(info));
      })
      .catch(() => alive && setOffline(true));
    return () => {
      alive = false;
    };
  }, [route.since, compareCount]);

  // The tour is fetched when it starts or its first steps show, and again
  // after a new scan.
  const touring = route.stop !== null;
  const wantsTour = touring || onOverview;
  useEffect(() => {
    if (!wantsTour) return;
    let alive = true;
    api
      .tour()
      .then((loaded) => alive && setTour(loaded))
      .catch(() => alive && setOffline(true));
    return () => {
      alive = false;
    };
  }, [wantsTour, scan]);

  const marks = useMemo(
    () => (view && route.since && impact && !("error" in impact) ? marksFor(view, impact) : null),
    [view, route.since, impact],
  );

  useEffect(() => {
    document.documentElement.dataset.theme = dark ? "dark" : "light";
  }, [dark]);

  const toggleTheme = () => {
    writeStorage("und-theme", dark ? "light" : "dark");
    setDark(!dark);
  };

  // A view that takes a moment to arrive says so. The first one says it
  // over the empty map; a later one in the status bar, while the view
  // before it stays on screen.
  const firstLoadLate = useLate(!view && !onOverview && !offline && !missing);
  const viewLate = useLate(!!view && !onOverview && view.id !== route.view && !offline && !missing);

  const { since, stop } = route;
  const select = useCallback(
    (id: string | null) => navigate({ view: route.view, selected: id, since, stop }, true),
    [navigate, route.view, since, stop],
  );
  const open = useCallback(
    (viewId: string, loaded?: View) => {
      // The map hands over a view it has already, so it is shown at once.
      if (loaded?.id === viewId) {
        views.current.set(viewId, loaded);
        setView(loaded);
      }
      navigate({ view: viewId, selected: null, since, stop });
    },
    [navigate, since, stop],
  );

  const visit = useCallback(
    (viewId: string, selected: string) => navigate({ view: viewId, selected, since, stop }),
    [navigate, since, stop],
  );

  /** How many stops the tour has. The number after the last one is its end screen. */
  const stops = tour?.steps.length ?? 0;
  /** What the map shows at a stop. At the end screen: the whole project. */
  const placeOf = useCallback(
    (at: number) => {
      const step = tour?.steps[at - 1];
      // The first steps are whole pages, not places on the map.
      if (step?.page) return { view: OVERVIEW, selected: null };
      return step ? { view: step.view, selected: step.node } : { view: ROOT, selected: null };
    },
    [tour],
  );

  /** True while the tour waits for the views on the way to its next stop. */
  const [waitingStop, setWaitingStop] = useState(false);
  const tourBusy = useLate(waitingStop, 150);
  /** Go to a stop of the tour (counted from 1), or end the tour (`null`). */
  const goToStop = useCallback(
    (next: number | null) => {
      setWaitingStop(false);
      if (next === null) {
        navigate({ view: route.view, selected: route.selected, since: null, stop: null }, true);
        return;
      }
      setRehearsing(false);
      // Before the tour has loaded, only the stop number is known.
      if (stops === 0) {
        navigate({ view: route.view, selected: route.selected, since: null, stop: next });
        return;
      }
      const at = Math.min(next, stops + 1);
      const place = placeOf(at);
      const ask = ++asked.current;
      const go = () => {
        if (ask !== asked.current) return;
        setWaitingStop(false);
        // The stop's view is shown in the same moment as its address, so
        // the map travels there straight from the view before.
        const kept = views.current.get(place.view);
        if (kept) setView(kept);
        navigate({ ...place, since: null, stop: at });
      };
      // The views on the way are usually fetched already. If not, the map
      // waits a moment for them, so it can travel instead of jump.
      const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
      if (place.view === OVERVIEW || (reduced ? knownView(place.view) : knowsWay(place.view))) go();
      else {
        setWaitingStop(true);
        const loadStop = reduced ? peekView(place.view) : loadWay(place.view);
        Promise.race([loadStop, new Promise((done) => setTimeout(done, 400))]).then(go);
      }
    },
    [navigate, route.view, route.selected, stops, placeOf, knownView, loadWay, peekView],
  );

  // A tour opened from a link starts at its stop once the tour has loaded.
  // A number past the end of the tour is its end screen.
  const arrivedAt = useMemo(() => ({ stop: null as number | null }), []);
  useEffect(() => {
    if (stops === 0 || stop === null || arrivedAt.stop === stop) return;
    const at = Math.min(stop, stops + 1);
    arrivedAt.stop = at;
    const place = placeOf(at);
    if (at !== stop || place.view !== route.view || place.selected !== route.selected) {
      navigate({ ...place, since: null, stop: at }, true);
    }
  }, [stops, stop, arrivedAt, navigate, placeOf, route.view, route.selected]);

  // True when the user has moved the map away from the stop.
  const stopPlace = stop !== null && stops > 0 ? placeOf(stop) : null;
  const away = !!stopPlace && (stopPlace.view !== route.view || stopPlace.selected !== route.selected);

  // The stops before and after this one are fetched ahead, with the views
  // on the way to them and to this one, so that going there does not wait.
  useEffect(() => {
    if (stop === null || !tour) return;
    if (route.view !== OVERVIEW) loadWay(route.view);
    loadWay(ROOT);
    for (const step of [tour.steps[stop], tour.steps[stop - 2]]) {
      if (!step || step.page) continue;
      loadWay(step.view);
      if (step.node && isNode(step.node)) loadDetail(step.node).catch(() => {});
    }
  }, [tour, stop, route.view, loadWay, loadDetail]);

  // Each stop starts with the top of the side panel in view.
  const dock = useRef<HTMLElement>(null);
  useEffect(() => {
    if (dock.current) dock.current.scrollTop = 0;
  }, [stop]);

  /** Show the changes since a commit, or stop showing them (`null`). */
  const compare = useCallback(
    (commit: string | null) => {
      navigate({ view: onOverview ? ROOT : route.view, selected: null, since: commit, stop: null }, !onOverview);
      setCompareCount((n) => n + 1);
      if (commit) setRehearsing(false);
    },
    [navigate, route.view, onOverview],
  );

  /** Start or stop Rehearse. It takes the place of the tour and the changes. */
  const rehearse = useCallback(
    (on: boolean) => {
      setRehearsing(on);
      if (on) navigate({ view: onOverview ? ROOT : route.view, selected: null, since: null, stop: null }, !onOverview);
    },
    [navigate, route.view, onOverview],
  );

  /** Go to the view in which a file, function or class is drawn. */
  const goTo = useCallback(
    (id: string) => {
      api
        .node(id)
        .then((found) => found && navigate({ view: found.home_view, selected: id, since, stop }))
        .catch(() => setOffline(true));
    },
    [navigate, since, stop],
  );

  // Escape lets go of the selection. During the tour it ends the tour, and
  // the arrow keys go to the next stop and the one before.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (isTyping(event.target)) return;
      // The first steps are the tour too: an empty address is step 1.
      const at = stop ?? (onOverview ? 1 : null);
      if (at === null) {
        if (event.key === "Escape" && route.selected) select(null);
        return;
      }
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (event.key !== "Escape" && event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
      // On the first steps there is no tour to end.
      if (event.key === "Escape" && onOverview) return;
      event.preventDefault();
      // A key that is held down moves the tour once.
      if (event.repeat) return;
      if (event.key === "Escape") goToStop(null);
      else if (event.key === "ArrowRight" && stops > 0 && at <= stops) goToStop(at + 1);
      else if (event.key === "ArrowLeft" && at > 1) goToStop(at - 1);
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [route.selected, select, stop, stops, goToStop, onOverview]);

  // Once someone has been past the first steps, later visits to this
  // project open on the map. Only the address the page opened with is
  // sent on: the project's name and "Tour" still lead to step 1.
  const opened = useRef(true);
  useEffect(() => {
    if (!project) return;
    if (!onOverview) {
      writeStorage(seenKey(project), "1");
    } else if (opened.current && route.stop === null && readStorage(seenKey(project))) {
      navigate({ view: ROOT, selected: null, since: null, stop: null }, true);
    }
    opened.current = false;
  }, [project, onOverview, route.stop, navigate]);

  // Empty until the server has said it, so a wrong name never flashes.
  const projectName = project?.name ?? "";
  useEffect(() => {
    document.title =
      view && !onOverview && view.id !== ROOT ? `${view.title} | ${projectName}` : projectName ? `${projectName} | und` : "und";
  }, [view, projectName, onOverview]);

  const crumbs = onOverview ? [] : (view?.breadcrumb ?? []);
  const node =
    [...(view?.nodes ?? []), ...(view?.outside ?? [])].find((candidate) => candidate.id === route.selected) ?? null;
  // Details that were fetched ahead are shown in the same moment as the
  // selection, without a "Loading" row between.
  const shownDetail =
    detail?.id === route.selected ? detail : ((route.selected && details.current.get(route.selected)) || null);
  const kinds = view ? [...new Set(view.nodes.map((candidate) => candidate.kind))] : [];
  // What the boxes of this view are, said once: "10 Rust files".
  const languages = view ? [...new Set(view.nodes.map((candidate) => candidate.subkind))] : [];
  const boxWord =
    kinds.length !== 1
      ? "item"
      : kinds[0] === "file" && languages.length === 1
        ? kindName("file", languages[0])
        : kindName(kinds[0]).toLowerCase();
  const hiddenLinks = view ? view.edges.filter((edge) => edge.implied).length : 0;
  const themeLabel = dark ? "Use light colors" : "Use dark colors";

  return (
    <div class="app">
      <header class="titlebar">
        <nav class="crumbs" aria-label="Where you are">
          <ol>
            {/* The project's name leads to its first page; "Map" to the map's top. */}
            <li>
              {onOverview ? (
                <span aria-current="page">{projectName}</span>
              ) : (
                <button type="button" title="The first steps: what the project is, its parts, where it starts" onClick={() => goToStop(1)}>
                  {projectName}
                </button>
              )}
            </li>
            {crumbs.map((crumb, index) => {
              const label = crumb.id === ROOT ? "Map" : crumb.label;
              return (
                <li key={crumb.id}>
                  {index < crumbs.length - 1 ? (
                    <button type="button" onClick={() => open(crumb.id)}>
                      {label}
                    </button>
                  ) : (
                    <span aria-current="page">{label}</span>
                  )}
                </li>
              );
            })}
          </ol>
        </nav>
        <Search onPick={(hit) => navigate({ view: hit.home_view, selected: hit.id, since, stop })} />
        <div class="toolbar">
          <button
            type="button"
            class="btn ghost"
            aria-pressed={touring || onOverview}
            onClick={() =>
              onOverview ? navigate({ view: ROOT, selected: null, since: null, stop: null }) : goToStop(touring ? null : 1)
            }
          >
            Tour
          </button>
          <button type="button" class="btn ghost" aria-pressed={rehearsing} onClick={() => rehearse(!rehearsing)}>
            Rehearse
          </button>
          {!saved && (
            <button
              type="button"
              class="btn ghost"
              aria-pressed={since !== null}
              title="What changed since your last commit, and what else that touches"
              onClick={() => compare(since ? null : "HEAD")}
            >
              Changes
            </button>
          )}
          <button type="button" class="icon-btn" aria-label={themeLabel} title={themeLabel} onClick={toggleTheme}>
            {dark ? <SunIcon /> : <MoonIcon />}
          </button>
        </div>
      </header>

      {onOverview && (
        <main class="intro-page">
          <Intro
            name={projectName}
            tour={tour}
            step={stop ?? 1}
            scan={scan}
            onStep={goToStop}
            onSkip={() => navigate({ view: ROOT, selected: null, since: null, stop: null })}
          />
        </main>
      )}
      <main class="stage" hidden={onOverview}>
        {view && !onOverview && (
          <MapView view={view} selected={route.selected} trace={trace?.reason === "ok" ? trace : null} marks={marks} allLinks={allLinks} onSelect={select} onOpen={open} onVisit={visit} load={peekView} parent={crumbs.length > 1 ? crumbs[crumbs.length - 2].id : null} known={knownView} guide={stopPlace && !away && view.id === route.view ? stop : null} tools={mapTools} />
        )}
        {firstLoadLate && <p class="notice">Loading the map…</p>}
        {missing && (
          <div class="notice" role="alert">
            <p>This part of the project is not in the map. It may have been renamed or deleted since the project was last read.</p>
            <button type="button" class="btn" onClick={() => open(ROOT)}>
              Go to the whole project
            </button>
          </div>
        )}
        {offline && (
          <div class="notice" role="alert">
            <p>
              The map cannot reach the <code>und</code> program. Run <code>und serve</code> in your project folder
              again. This page reconnects by itself.
            </p>
          </div>
        )}
      </main>

      <aside class="dock" aria-label="Details" ref={dock} hidden={onOverview}>
        {stop !== null && (
          <TourPanel
            tour={tour}
            stop={stop}
            described={!!route.selected && tour?.steps[stop - 1]?.node === route.selected}
            away={away}
            onStop={goToStop}
            onEnd={() => goToStop(null)}
            onRehearse={() => rehearse(true)}
            busy={tourBusy}
          />
        )}
        {rehearsing && (
          <RehearsePanel
            onShow={(viewId, id) => navigate({ view: viewId, selected: id, since: null, stop: null })}
            onEnd={() => rehearse(false)}
          />
        )}
        {/* The changes stay in their place above the details of a selected
            box, so they never vanish and come back when a part is opened. */}
        {since && (
          <ChangesPanel since={since} answer={impact} onCompare={compare} onStop={() => compare(null)} onGoTo={goTo} />
        )}
        {view && !(since && !route.selected) && !((touring || rehearsing) && !route.selected) && (
          <Panel
            // During the tour, the details of each stop come in after its words.
            key={touring ? `stop:${stop}` : "details"}
            view={view}
            project={project}
            selected={route.selected}
            node={node}
            detail={shownDetail}
            trace={trace}
            onSelect={select}
            onOpen={open}
            onGoTo={goTo}
            onVisit={visit}
          />
        )}
      </aside>

      {/* Words on the left; buttons on the right, which never move: a note
          that comes and goes ("Map updated") sits left of them. */}
      <footer class="statusbar">
        {view && !onOverview && (
          <>
            <span>{count(view.nodes.length, boxWord)}</span>
            <span>
              {hiddenLinks > 0 && !allLinks
                ? `${view.edges.length - hiddenLinks} of ${count(view.edges.length, "link")} shown`
                : count(view.edges.length, "link")}
            </span>
            {/* The lines to places outside the view are on screen too. */}
            {(view.outside_edges?.length ?? 0) > 0 && <span>{count(view.outside_edges!.length, "line")} to other places</span>}
            <span class="status-hint">An arrow points at the thing that is used</span>
            {(crumbs.length > 1 || view.nodes.some((node) => node.opens)) && (
              <span class="status-hint">
                {[view.nodes.some((node) => node.opens) && "Zoom in on a box to go inside it", crumbs.length > 1 && "Zoom out to go back"]
                  .filter(Boolean)
                  .join(". ")}
              </span>
            )}
            {view.edges.some((edge) => edge.inferred_only) && (
              <span class="status-hint">Dashed line: a likely link, matched by a name or a web address</span>
            )}
          </>
        )}
        <span class="status-space" />
        {viewLate && <span>Loading this part…</span>}
        {updated && (
          <span class="status-news" title="und read the project again, or new descriptions were added. What you see is up to date.">
            Map updated
          </span>
        )}
        {!onOverview && (
          <>
            {view && hiddenLinks > 0 && (
              <button
                type="button"
                class="btn ghost"
                aria-pressed={allLinks}
                title="A link is left out when other links already lead the same way: with A to B and B to C drawn, A to C is left out. Point at a box to see all of its links."
                onClick={() => setAllLinks(!allLinks)}
              >
                All links
              </button>
            )}
            <button type="button" class="icon-btn" aria-label="Zoom out" title="Zoom out" onClick={() => mapTools.current?.zoom(1 / 1.35)}>
              <MinusIcon />
            </button>
            <button type="button" class="icon-btn" aria-label="Zoom in" title="Zoom in" onClick={() => mapTools.current?.zoom(1.35)}>
              <PlusIcon />
            </button>
            <button
              type="button"
              class="btn ghost"
              title="Show the whole view, as small as names can still be read. Press again to show every box, however small."
              onClick={() => mapTools.current?.fit()}
            >
              Fit
            </button>
          </>
        )}
      </footer>
    </div>
  );
}
