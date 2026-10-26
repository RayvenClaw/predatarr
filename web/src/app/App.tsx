import { QueryClient, QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { Component, lazy, Suspense, useEffect, type ReactNode } from "react";
import { Link, Route, Routes, useLocation } from "react-router";
import { ApiError, isTransient, onUnauthorized } from "../api/client";
import { Button, buttonClass, Card, EmptyState, Loading, PageHeader } from "../components/ui";
import { signedOut, useMe } from "./auth";
import { Login, Setup, Unreachable } from "./Login";
import { LiveEvents } from "../lib/events";
import { Shell } from "./Shell";

// Route-level code splitting keeps the initial bundle small (SPEC §7.7).
const DashboardPage = lazy(() =>
  import("../pages/dashboard/DashboardPage").then((m) => ({ default: m.DashboardPage })),
);
const InstancesPage = lazy(() =>
  import("../pages/instances/InstancesPage").then((m) => ({ default: m.InstancesPage })),
);
const InstanceDetailPage = lazy(() =>
  import("../pages/instances/InstanceDetailPage").then((m) => ({
    default: m.InstanceDetailPage,
  })),
);
const FindingsPage = lazy(() =>
  import("../pages/findings/FindingsPage").then((m) => ({ default: m.FindingsPage })),
);
const TargetsPage = lazy(() =>
  import("../pages/targets/TargetsPage").then((m) => ({ default: m.TargetsPage })),
);
const TargetEditorPage = lazy(() =>
  import("../pages/targets/TargetEditorPage").then((m) => ({ default: m.TargetEditorPage })),
);
const ActivityPage = lazy(() =>
  import("../pages/activity/ActivityPage").then((m) => ({ default: m.ActivityPage })),
);
const HistoryPage = lazy(() =>
  import("../pages/history/HistoryPage").then((m) => ({ default: m.HistoryPage })),
);
const DownloadsPage = lazy(() =>
  import("../pages/downloads/DownloadsPage").then((m) => ({ default: m.DownloadsPage })),
);
const LogsPage = lazy(() =>
  import("../pages/logs/LogsPage").then((m) => ({ default: m.LogsPage })),
);
const UpcomingPage = lazy(() =>
  import("../pages/discovery/UpcomingPage").then((m) => ({ default: m.UpcomingPage })),
);
const DiscoveryPage = lazy(() =>
  import("../pages/discovery/DiscoveryPage").then((m) => ({ default: m.DiscoveryPage })),
);
const IndexersPage = lazy(() =>
  import("../pages/indexers/IndexersPage").then((m) => ({ default: m.IndexersPage })),
);
const SyncPage = lazy(() =>
  import("../pages/indexers/SyncPage").then((m) => ({ default: m.SyncPage })),
);
const ImportPage = lazy(() =>
  import("../pages/indexers/ImportPage").then((m) => ({ default: m.ImportPage })),
);
const RequestsPage = lazy(() =>
  import("../pages/indexers/RequestsPage").then((m) => ({ default: m.RequestsPage })),
);
const ArrRequestPage = lazy(() =>
  import("../pages/indexers/ArrRequestPage").then((m) => ({ default: m.ArrRequestPage })),
);
const CachePage = lazy(() =>
  import("../pages/indexers/CachePage").then((m) => ({ default: m.CachePage })),
);
const StatsPage = lazy(() =>
  import("../pages/indexers/StatsPage").then((m) => ({ default: m.StatsPage })),
);
const SmartIndexingPage = lazy(() =>
  import("../pages/indexers/SmartIndexingPage").then((m) => ({ default: m.SmartIndexingPage })),
);
const SmartStatsPage = lazy(() =>
  import("../pages/indexers/SmartStatsPage").then((m) => ({ default: m.SmartStatsPage })),
);
const ReleaseFilterPage = lazy(() =>
  import("../pages/indexers/ReleaseFilterPage").then((m) => ({ default: m.ReleaseFilterPage })),
);
const TitlesPage = lazy(() =>
  import("../pages/titles/TitlesPage").then((m) => ({ default: m.TitlesPage })),
);
const SettingsPage = lazy(() =>
  import("../pages/settings/SettingsPage").then((m) => ({ default: m.SettingsPage })),
);

export function makeQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        // Retry only outages (a restart behind a proxy), twice; any other error will not fix itself.
        retry: (count, e) => count < 2 && isTransient(e),
        // Showing the tab again fetches only what live events marked stale while it was hidden
        // (lib/events.ts) or what failed, not everything past its staleTime.
        refetchOnWindowFocus: (q) => q.state.isInvalidated,
        staleTime: 5_000,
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

  // Any 401 after sign-in means the session expired or was revoked.
  useEffect(() => onUnauthorized(() => signedOut(qc)), [qc]);

  if (me.isPending) return <Loading />;
  if (me.isError) {
    if (me.error instanceof ApiError && me.error.code === "setup_required") return <Setup />;
    return <Unreachable onRetry={() => void me.refetch()} />;
  }
  if (me.data === null) return <Login />;

  return (
    <Shell me={me.data}>
      <LiveEvents />
      <PageBoundary resetKey={location.key}>
        <Suspense fallback={<Loading />}>
          <Routes>
            <Route index element={<DashboardPage />} />
            <Route path="findings" element={<FindingsPage />} />
            <Route path="targets" element={<TargetsPage />} />
            <Route path="targets/:id" element={<TargetEditorPage />} />
            <Route path="instances" element={<InstancesPage />} />
            <Route path="instances/:id" element={<InstanceDetailPage />} />
            <Route path="activity" element={<ActivityPage />} />
            <Route path="history" element={<HistoryPage />} />
            <Route path="downloads" element={<DownloadsPage />} />
            <Route path="logs" element={<LogsPage />} />
            <Route path="upcoming" element={<UpcomingPage />} />
            <Route path="discovery" element={<DiscoveryPage />} />
            <Route path="indexers" element={<IndexersPage />} />
            <Route path="indexers/sync" element={<SyncPage />} />
            <Route path="indexers/import" element={<ImportPage />} />
            <Route path="indexers/requests" element={<RequestsPage />} />
            <Route path="indexers/requests/arr/:id" element={<ArrRequestPage />} />
            <Route path="indexers/cache" element={<CachePage />} />
            <Route path="indexers/stats" element={<StatsPage />} />
            <Route path="smart-indexing" element={<SmartIndexingPage />} />
            <Route path="smart-indexing/stats" element={<SmartStatsPage />} />
            <Route path="indexers/filter" element={<ReleaseFilterPage />} />
            <Route path="titles" element={<TitlesPage />} />
            <Route path="settings" element={<SettingsPage />} />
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
      <AuthGate />
    </QueryClientProvider>
  );
}
