// The whole screen: a top bar (where you are, search), the map, and the
// side panel. This file also keeps the address bar in step with what is
// shown, so the browser's Back button and shared links work.

import { useCallback, useEffect, useMemo, useRef, useState } from "preact/hooks";
import { api, saved, type ImpactAnswer, type NodeDetail, type Project, type Tour, type View } from "./api";
import { marksFor } from "./changes";
import { ChangesPanel } from "./ChangesPanel";
import { MinusIcon, MoonIcon, PlusIcon, SunIcon } from "./Icons";
import { MapView, type MapTools } from "./MapView";
import { Panel } from "./Panel";
import { RehearsePanel } from "./RehearsePanel";
import { isTyping, Search } from "./Search";
import { TourPanel } from "./TourPanel";
import { count, kindName } from "./words";

const ROOT = "root";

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
    view: params.get("v") || ROOT,
    selected: params.get("s"),
    since: params.get("d"),
    stop: stop >= 1 ? stop : null,
  };
}

function writeRoute(route: Route, replace: boolean) {
  const params = new URLSearchParams();
  if (route.view !== ROOT) params.set("v", route.view);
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
  const [dark, setDark] = useState(() => localStorage.getItem("und-theme") !== "light");
  /** Also draw the links that a path of other links already explains. */
  const [allLinks, setAllLinks] = useState(false);

  const scan = project?.scanned_at ?? null;

  // The views that were fetched since the last scan. The map asks for the
  // views next to the one it shows, so that zooming into them does not wait.
  const views = useRef(new Map<string, View>());
  const viewsOf = useRef(scan);
  if (viewsOf.current !== scan) {
    viewsOf.current = scan;
    views.current.clear();
  }
  const loadView = useCallback(async (id: string) => {
    const kept = views.current.get(id);
    if (kept) return kept;
    const loaded = await api.view(id);
    if (loaded) views.current.set(id, loaded);
    return loaded;
  }, []);
  /** For the map: the same, and `null` when the server does not answer. */
  const peekView = useCallback((id: string) => loadView(id).catch(() => null), [loadView]);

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

  useEffect(() => {
    let alive = true;
    loadView(route.view)
      .then((loaded) => {
        if (!alive) return;
        setMissing(!loaded);
        if (loaded) setView(loaded);
      })
      .catch(() => alive && setOffline(true));
    return () => {
      alive = false;
    };
  }, [route.view, scan, loadView]);

  // Layers and folders are described by the map itself. Files, functions
  // and classes have more details on the server.
  useEffect(() => {
    const id = route.selected;
    if (!id || id.startsWith("layer:")) {
      setDetail(null);
      return;
    }
    let alive = true;
    setDetail((old) => (old?.id === id ? old : null));
    api
      .node(id)
      .then((loaded) => alive && setDetail(loaded))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [route.selected, scan]);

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

  // The tour is fetched when it starts, and again after a new scan.
  const touring = route.stop !== null;
  useEffect(() => {
    if (!touring) return;
    let alive = true;
    api
      .tour()
      .then((loaded) => alive && setTour(loaded))
      .catch(() => alive && setOffline(true));
    return () => {
      alive = false;
    };
  }, [touring, scan]);

  const marks = useMemo(
    () => (view && route.since && impact && !("error" in impact) ? marksFor(view, impact) : null),
    [view, route.since, impact],
  );

  useEffect(() => {
    document.documentElement.dataset.theme = dark ? "dark" : "light";
  }, [dark]);

  const toggleTheme = () => {
    localStorage.setItem("und-theme", dark ? "light" : "dark");
    setDark(!dark);
  };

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

  /** Go to a stop of the tour (counted from 1), or end the tour (`null`). */
  const goToStop = useCallback(
    (next: number | null) => {
      if (next === null) {
        navigate({ view: route.view, selected: route.selected, since: null, stop: null }, true);
        return;
      }
      setRehearsing(false);
      const step = tour?.steps[next - 1];
      // Before the tour has loaded, only the stop number is known.
      navigate({ view: step?.view ?? route.view, selected: step ? step.node : route.selected, since: null, stop: next });
    },
    [navigate, route.view, route.selected, tour],
  );

  // A tour opened from a link starts at its stop once the tour has loaded.
  const arrivedAt = useMemo(() => ({ stop: null as number | null }), []);
  useEffect(() => {
    if (!tour || stop === null || arrivedAt.stop === stop) return;
    arrivedAt.stop = stop;
    const step = tour.steps[stop - 1];
    if (step && (step.view !== route.view || step.node !== route.selected)) {
      navigate({ view: step.view, selected: step.node, since: null, stop }, true);
    }
  }, [tour, stop, arrivedAt, navigate, route.view, route.selected]);

  /** Show the changes since a commit, or stop showing them (`null`). */
  const compare = useCallback(
    (commit: string | null) => {
      navigate({ view: route.view, selected: null, since: commit, stop: null }, true);
      setCompareCount((n) => n + 1);
      if (commit) setRehearsing(false);
    },
    [navigate, route.view],
  );

  /** Start or stop Rehearse. It takes the place of the tour and the changes. */
  const rehearse = useCallback(
    (on: boolean) => {
      setRehearsing(on);
      if (on) navigate({ view: route.view, selected: null, since: null, stop: null }, true);
    },
    [navigate, route.view],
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

  // Escape lets go of the selection.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isTyping(event.target) && route.selected) select(null);
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [route.selected, select]);

  const projectName = project?.name ?? "Project";
  useEffect(() => {
    document.title = view && view.id !== ROOT ? `${view.title} | ${projectName}` : `${projectName} | ünd`;
  }, [view, projectName]);

  const crumbs = view?.breadcrumb ?? [];
  const node = view?.nodes.find((candidate) => candidate.id === route.selected) ?? null;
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
            {crumbs.map((crumb, index) => {
              const label = crumb.id === ROOT ? projectName : crumb.label;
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
          <button type="button" class="btn ghost" aria-pressed={touring} onClick={() => goToStop(touring ? null : 1)}>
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

      <main class="stage">
        {view && (
          <MapView view={view} selected={route.selected} marks={marks} allLinks={allLinks} onSelect={select} onOpen={open} load={peekView} parent={crumbs.length > 1 ? crumbs[crumbs.length - 2].id : null} tools={mapTools} />
        )}
        {!view && !offline && !missing && <p class="notice">Loading the map…</p>}
        {missing && (
          <div class="notice" role="alert">
            <p>This part of the project is not in the map. It may have been renamed or deleted since the last scan.</p>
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

      <aside class="dock" aria-label="Details">
        {stop !== null && (
          <TourPanel
            tour={tour}
            stop={stop}
            described={!!route.selected && tour?.steps[stop - 1]?.node === route.selected}
            onStop={goToStop}
            onEnd={() => goToStop(null)}
          />
        )}
        {rehearsing && (
          <RehearsePanel
            onShow={(viewId, id) => navigate({ view: viewId, selected: id, since: null, stop: null })}
            onEnd={() => rehearse(false)}
          />
        )}
        {since && !route.selected && (
          <ChangesPanel since={since} answer={impact} onCompare={compare} onStop={() => compare(null)} onGoTo={goTo} />
        )}
        {view && !(since && !route.selected) && !((touring || rehearsing) && !route.selected) && (
          <Panel
            view={view}
            selected={route.selected}
            node={node}
            detail={detail}
            onSelect={select}
            onOpen={open}
            onGoTo={goTo}
          />
        )}
      </aside>

      <footer class="statusbar">
        {view && (
          <>
            <span>{count(view.nodes.length, boxWord)}</span>
            {hiddenLinks > 0 ? (
              <>
                <span>
                  {allLinks ? count(view.edges.length, "link") : `${view.edges.length - hiddenLinks} of ${count(view.edges.length, "link")} shown`}
                </span>
                <button
                  type="button"
                  class="btn ghost"
                  aria-pressed={allLinks}
                  title="A link is left out when other links already lead the same way: with A to B and B to C drawn, A to C is left out. Point at a box to see all of its links."
                  onClick={() => setAllLinks(!allLinks)}
                >
                  All links
                </button>
              </>
            ) : (
              <span>{count(view.edges.length, "link")}</span>
            )}
            <span class="status-hint">An arrow points at the thing that is used</span>
            {(crumbs.length > 1 || view.nodes.some((node) => node.opens)) && (
              <span class="status-hint">
                {[view.nodes.some((node) => node.opens) && "Zoom in on a box to go inside it", crumbs.length > 1 && "Zoom out to go back"]
                  .filter(Boolean)
                  .join(". ")}
              </span>
            )}
            {view.edges.some((edge) => edge.inferred_only) && (
              <span class="status-hint">Dashed line: a likely link, matched by name only</span>
            )}
          </>
        )}
        <span class="status-space" />
        <button type="button" class="icon-btn" aria-label="Zoom out" title="Zoom out" onClick={() => mapTools.current?.zoom(1 / 1.35)}>
          <MinusIcon />
        </button>
        <button type="button" class="icon-btn" aria-label="Zoom in" title="Zoom in" onClick={() => mapTools.current?.zoom(1.35)}>
          <PlusIcon />
        </button>
        <button type="button" class="btn ghost" title="Show every box" onClick={() => mapTools.current?.fit()}>
          Fit
        </button>
      </footer>
    </div>
  );
}
