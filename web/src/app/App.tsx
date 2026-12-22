import { QueryClient, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { Component, lazy, Suspense, useEffect, type ComponentType, type ReactNode } from "react";
import { Link, matchPath, Route, Routes, useLocation } from "react-router";
import { ApiError, basePath, isTransient, onUnauthorized } from "../api/client";
import {
  Button,
  buttonClass,
  Card,
  EmptyState,
  LeavePrompt,
  Loading,
  PageHeader,
} from "../components/ui";
import { signedOut, useMe } from "./auth";
import { Login, Setup, Unreachable } from "./Login";
import { deepList, LiveEvents, STALE_MS } from "../lib/events";
import { Shell } from "./Shell";

// Someone who may only watch gets their own small app, and nobody else loads its code.
const ViewerApp = lazy(() =>
  import("../pages/viewer/ViewerApp").then((m) => ({ default: m.ViewerApp })),
);

/**
 * Every page's code is its own chunk (SPEC §7.7), fetched before it is needed: the page at the
 * address loads beside the sign-in check, a link's page when it is pointed at, focused or touched.
 * The built page also prefetches every page's files into the cache (scripts/prefetch-pages.ts).
 * A tap then shows the page at once.
 */
function page<M>(load: () => Promise<M>, pick: (m: M) => ComponentType) {
  return { load, Component: lazy(() => load().then((m) => ({ default: pick(m) }))) };
}

const PAGES: { path: string; load: () => Promise<unknown>; Component: ComponentType }[] = [
  {
    path: "",
    ...page(
      () => import("../pages/dashboard/DashboardPage"),
      (m) => m.DashboardPage,
    ),
  },
  {
    path: "library",
    ...page(
      () => import("../pages/library/LibraryPage"),
      (m) => m.LibraryPage,
    ),
  },
  {
    path: "library/:id",
    ...page(
      () => import("../pages/library/TitlePage"),
      (m) => m.TitlePage,
    ),
  },
  {
    path: "storage",
    ...page(
      () => import("../pages/storage/StoragePage"),
      (m) => m.StoragePage,
    ),
  },
  {
    path: "film-series",
    ...page(
      () => import("../pages/film-series/FilmSeriesPage"),
      (m) => m.FilmSeriesPage,
    ),
  },
  {
    path: "nzb-library",
    ...page(
      () => import("../pages/nzb-library/NzbLibraryPage"),
      (m) => m.NzbLibraryPage,
    ),
  },
  {
    path: "moments",
    ...page(
      () => import("../pages/moments/MomentsPage"),
      (m) => m.MomentsPage,
    ),
  },
  {
    path: "findings",
    ...page(
      () => import("../pages/findings/FindingsPage"),
      (m) => m.FindingsPage,
    ),
  },
  {
    path: "stuck",
    ...page(
      () => import("../pages/stuck/StuckPage"),
      (m) => m.StuckPage,
    ),
  },
  {
    path: "targets",
    ...page(
      () => import("../pages/targets/TargetsPage"),
      (m) => m.TargetsPage,
    ),
  },
  {
    path: "targets/:id",
    ...page(
      () => import("../pages/targets/TargetEditorPage"),
      (m) => m.TargetEditorPage,
    ),
  },
  {
    path: "instances",
    ...page(
      () => import("../pages/instances/InstancesPage"),
      (m) => m.InstancesPage,
    ),
  },
  {
    path: "instances/:id",
    ...page(
      () => import("../pages/instances/InstanceDetailPage"),
      (m) => m.InstanceDetailPage,
    ),
  },
  {
    path: "activity",
    ...page(
      () => import("../pages/activity/ActivityPage"),
      (m) => m.ActivityPage,
    ),
  },
  {
    path: "history",
    ...page(
      () => import("../pages/history/HistoryPage"),
      (m) => m.HistoryPage,
    ),
  },
  {
    path: "downloads",
    ...page(
      () => import("../pages/downloads/DownloadsPage"),
      (m) => m.DownloadsPage,
    ),
  },
  {
    path: "downloads/claims",
    ...page(
      () => import("../pages/downloads/QualityClaimsPage"),
      (m) => m.QualityClaimsPage,
    ),
  },
  {
    path: "streams",
    ...page(
      () => import("../pages/streams/StreamsPage"),
      (m) => m.StreamsPage,
    ),
  },
  {
    path: "logs",
    ...page(
      () => import("../pages/logs/LogsPage"),
      (m) => m.LogsPage,
    ),
  },
  {
    path: "add",
    ...page(
      () => import("../pages/add/AddTitlePage"),
      (m) => m.AddTitlePage,
    ),
  },
  {
    path: "upcoming",
    ...page(
      () => import("../pages/discovery/UpcomingPage"),
      (m) => m.UpcomingPage,
    ),
  },
  {
    path: "discovery",
    ...page(
      () => import("../pages/discovery/DiscoveryPage"),
      (m) => m.DiscoveryPage,
    ),
  },
  {
    path: "indexers",
    ...page(
      () => import("../pages/indexers/IndexersPage"),
      (m) => m.IndexersPage,
    ),
  },
  {
    path: "indexers/sync",
    ...page(
      () => import("../pages/indexers/SyncPage"),
      (m) => m.SyncPage,
    ),
  },
  {
    path: "indexers/import",
    ...page(
      () => import("../pages/indexers/ImportPage"),
      (m) => m.ImportPage,
    ),
  },
  {
    path: "indexers/clients",
    ...page(
      () => import("../pages/indexers/ClientsPage"),
      (m) => m.ClientsPage,
    ),
  },
  {
    path: "indexers/search",
    ...page(
      () => import("../pages/indexers/SearchPage"),
      (m) => m.SearchPage,
    ),
  },
  {
    path: "indexers/requests",
    ...page(
      () => import("../pages/indexers/RequestsPage"),
      (m) => m.RequestsPage,
    ),
  },
  {
    path: "indexers/requests/arr/:id",
    ...page(
      () => import("../pages/indexers/ArrRequestPage"),
      (m) => m.ArrRequestPage,
    ),
  },
  {
    path: "indexers/cache",
    ...page(
      () => import("../pages/indexers/CachePage"),
      (m) => m.CachePage,
    ),
  },
  {
    path: "indexers/stats",
    ...page(
      () => import("../pages/indexers/StatsPage"),
      (m) => m.StatsPage,
    ),
  },
  {
    path: "smart-indexing",
    ...page(
      () => import("../pages/indexers/SmartIndexingPage"),
      (m) => m.SmartIndexingPage,
    ),
  },
  {
    path: "smart-indexing/stats",
    ...page(
      () => import("../pages/indexers/SmartStatsPage"),
      (m) => m.SmartStatsPage,
    ),
  },
  {
    path: "indexers/filter",
    ...page(
      () => import("../pages/indexers/ReleaseFilterPage"),
      (m) => m.ReleaseFilterPage,
    ),
  },
  {
    path: "titles",
    ...page(
      () => import("../pages/titles/TitlesPage"),
      (m) => m.TitlesPage,
    ),
  },
  {
    path: "watch/library/:entry",
    ...page(
      () => import("../pages/watch/WatchPage"),
      (m) => m.LibraryWatchPage,
    ),
  },
  {
    path: "watch/:id",
    ...page(
      () => import("../pages/watch/WatchPage"),
      (m) => m.WatchPage,
    ),
  },
  {
    path: "settings",
    ...page(
      () => import("../pages/settings/SettingsPage"),
      (m) => m.SettingsPage,
    ),
  },
  {
    path: "settings/:group",
    ...page(
      () => import("../pages/settings/SettingsPage"),
      (m) => m.SettingsPage,
    ),
  },
];

/** Fetch the code of the page at `pathname` (below the base path), if it is one of ours. */
export function preloadRoute(pathname: string) {
  const hit = PAGES.find((p) => matchPath({ path: `/${p.path}`, end: true }, pathname));
  // A failure shows when the page renders, with the boundary's Reload.
  hit?.load().catch(() => {});
}

/** The address of a link inside the app, below the base path; null for anything else. */
export function appPath(href: string): string | null {
  const url = new URL(href, document.baseURI);
  const base = basePath();
  if (url.origin !== window.location.origin) return null;
  if (base === "/") return url.pathname;
  if (url.pathname !== base && !url.pathname.startsWith(`${base}/`)) return null;
  return url.pathname.slice(base.length) || "/";
}

/** Preloads a link's page when it is pointed at, focused or touched: before the click lands. */
function usePreloadLinks() {
  useEffect(() => {
    const onIntent = (e: Event) => {
      const a = e.target instanceof Element ? e.target.closest("a[href]") : null;
      if (!(a instanceof HTMLAnchorElement)) return;
      const path = appPath(a.href);
      if (path !== null) preloadRoute(path);
    };
    const opts = { capture: true, passive: true };
    document.addEventListener("pointerover", onIntent, opts);
    document.addEventListener("focusin", onIntent, opts);
    document.addEventListener("touchstart", onIntent, opts);
    return () => {
      document.removeEventListener("pointerover", onIntent, opts);
      document.removeEventListener("focusin", onIntent, opts);
      document.removeEventListener("touchstart", onIntent, opts);
    };
  }, []);
}

export function makeQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        // navigator.onLine would pause every request without a word, and hold a mutation back for
        // hours. Let it fail: the retries and error states below know what to do.
        networkMode: "always",
        // Retry only outages (a restart behind a proxy), twice; any other error will not fix itself.
        retry: (count, e) => count < 2 && isTransient(e),
        // Showing the tab again fetches only what live events marked stale while it was hidden
        // (lib/events.ts) or what failed, not everything past its staleTime.
        refetchOnWindowFocus: (q) => q.state.isInvalidated || q.state.status === "error",
        // Coming back to a list scrolled deep would ask for every page it holds, in turn, and the
        // scroll position it restores needs none of them unless a live event changed something.
        refetchOnMount: (q) => !deepList(q) || q.state.isInvalidated,
        staleTime: STALE_MS,
      },
      mutations: {
        networkMode: "always",
        // A finished mutation's input and answer (a parsed backup of up to 4 MB, a new key's
        // secret) stay in the cache for TanStack's default five minutes once no component
        // watches it, yet nothing reads them there: a remounted form starts afresh. Not 0:
        // TanStack re-checks a running mutation nobody watches every gcTime.
        gcTime: 1_000,
      },
    },
  });
}

/**
 * A failed `import()` of a route's code or styles (Vite preloads a route's CSS before its code):
 * the server was updated since this page loaded.
 */
const isChunkError = (e: unknown) =>
  e instanceof Error &&
  /dynamically imported module|Importing a module script failed|error loading dynamically|Unable to preload CSS/i.test(
    e.message,
  );

/**
 * Catches what a page throws so the shell and the navigation stay usable. Any navigation (a new
 * `resetKey`) tries again, so one broken page does not take every other page with it.
 */
interface BoundaryState {
  failed: "chunk" | "error" | null;
  key: string;
}

export class PageBoundary extends Component<
  { resetKey: string; children: ReactNode },
  BoundaryState
> {
  state: BoundaryState = { failed: null, key: this.props.resetKey };

  static getDerivedStateFromError(e: unknown): Partial<BoundaryState> {
    return { failed: isChunkError(e) ? "chunk" : "error" };
  }

  static getDerivedStateFromProps(props: { resetKey: string }, state: BoundaryState) {
    return props.resetKey === state.key ? null : { failed: null, key: props.resetKey };
  }

  render() {
    if (this.state.failed === "chunk") {
      return (
        <EmptyState
          title="This page failed to load"
          action={<Button onClick={() => window.location.reload()}>Reload</Button>}
        >
          predatarr may have been updated. Reload to fetch the new version.
        </EmptyState>
      );
    }
    if (this.state.failed === "error") {
      return (
        <EmptyState
          title="Something went wrong on this page"
          action={
            <Link className={buttonClass()} to="/">
              Go to the dashboard
            </Link>
          }
        >
          The other pages still work. The browser console has the details.
        </EmptyState>
      );
    }
    return this.props.children;
  }
}

/**
 * The last line: an error outside any page (the shell, the navigation's counts) shows a way back
 * instead of a blank window.
 */
export class AppBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <main className="app-failed">
        <EmptyState
          title="predatarr hit an error"
          action={<Button onClick={() => window.location.reload()}>Reload</Button>}
        >
          Reloading usually fixes it. The browser console has the details.
        </EmptyState>
      </main>
    );
  }
}

function NotFound() {
  return (
    <>
      <PageHeader title="Page not found" />
      <Card>
        <EmptyState
          title="No page has this address"
          action={
            <Link className={buttonClass()} to="/">
              Go to the dashboard
            </Link>
          }
        >
          It may have moved, or the link is mistyped.
        </EmptyState>
      </Card>
    </>
  );
}

function AuthGate() {
  const qc = useQueryClient();
  // A new history entry, even to the same address, retries a page that failed.
  const location = useLocation();
  const me = useMe();
  usePreloadLinks();

  // Any 401 after sign-in means the session expired or was revoked.
  useEffect(() => onUnauthorized(() => signedOut(qc)), [qc]);

  if (me.isPending) return <Loading />;
  // A failed refresh of a known session keeps the app: only a first answer decides.
  if (me.isError && me.data === undefined) {
    if (me.error instanceof ApiError && me.error.code === "setup_required") return <Setup />;
    return <Unreachable onRetry={() => void me.refetch()} />;
  }
  if (me.data === null) return <Login />;
  if (me.data.role === "viewer") {
    return (
      <PageBoundary resetKey={location.key}>
        <Suspense fallback={<Loading />}>
          <ViewerApp me={me.data}>
            <LeavePrompt />
          </ViewerApp>
        </Suspense>
      </PageBoundary>
    );
  }

  return (
    <Shell me={me.data}>
      <LiveEvents />
      <LeavePrompt />
      <PageBoundary resetKey={location.key}>
        <Suspense fallback={<Loading />}>
          <Routes>
            {PAGES.map(({ path, Component }) =>
              path === "" ? (
                <Route key="index" index element={<Component />} />
              ) : (
                <Route key={path} path={path} element={<Component />} />
              ),
            )}
            <Route path="*" element={<NotFound />} />
          </Routes>
        </Suspense>
      </PageBoundary>
    </Shell>
  );
}

/** Everything below the router; tests mount this inside a MemoryRouter. */
export function App({ queryClient }: { queryClient: QueryClient }) {
  return (
    <QueryClientProvider client={queryClient}>
      <AppBoundary>
        <AuthGate />
      </AppBoundary>
    </QueryClientProvider>
  );
}
