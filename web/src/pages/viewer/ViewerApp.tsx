/**
 * What a viewer sees instead of the app (SPEC §8.1.2): the NZB library to watch from, the player, their moments and
 * their own sign-in. Its own chunk, so nobody else loads it.
 */
import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense, useState, type ReactNode } from "react";
import { Link, Navigate, NavLink, Route, Routes, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { useLogout, type Me } from "../../app/auth";
import { Logo } from "../../components/Logo";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  Card,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  NoMatches,
  PageHeader,
  Progress,
  ui,
} from "../../components/ui";
import { onServer } from "../nzb-library/keep";
import {
  arrange,
  childrenOf,
  NZB_FOLDERS_KEY,
  NZB_LIBRARY_KEY,
  pathTo,
  type NzbEntry,
} from "../nzb-library/model";
import { posterUrl } from "../nzb-library/Poster";
import { useProgress, type EntryProgress } from "../nzb-library/progress";
import s from "./Viewer.module.css";

const LibraryWatchPage = lazy(() =>
  import("../watch/WatchPage").then((m) => ({ default: m.LibraryWatchPage })),
);
const WatchPage = lazy(() => import("../watch/WatchPage").then((m) => ({ default: m.WatchPage })));
const MomentsPage = lazy(() =>
  import("../moments/MomentsPage").then((m) => ({ default: m.MomentsPage })),
);
const AccountCards = lazy(() =>
  import("../settings/SettingsPage").then((m) => ({ default: m.AccountCards })),
);

/** How far someone is in an entry, in whole percent; null before its start or with no known length. */
function percent(p: EntryProgress | undefined): number | null {
  if (!p) return null;
  if (p.watched) return 100;
  return p.duration > 0 && p.seconds > 0
    ? Math.min(99, Math.floor((100 * p.seconds) / p.duration))
    : null;
}

/** Tiles shown at first and added by "Show more". */
const TILES = 120;

function Tile({ entry, back, done }: { entry: NzbEntry; back: string; done: number | null }) {
  const poster = posterUrl(entry);
  return (
    <li>
      <Link className={s.tile} to={`/watch/library/${entry.id}?back=${encodeURIComponent(back)}`}>
        {poster ? (
          <img className={s.poster} src={poster} alt="" loading="lazy" decoding="async" />
        ) : (
          <span className={s.poster} aria-hidden="true">
            {entry.name.slice(0, 1).toUpperCase()}
          </span>
        )}
        <span className={s.name}>{entry.name}</span>
        {done !== null && <Progress value={done} max={100} label={`${done}% watched`} />}
      </Link>
    </li>
  );
}

export function ViewerLibrary() {
  const [params, setParams] = useSearchParams();
  const [filter, setFilter] = useState("");
  const [shown, setShown] = useState(TILES);
  const entries = useQuery({
    queryKey: NZB_LIBRARY_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library", { signal })),
  });
  const folders = useQuery({
    queryKey: NZB_FOLDERS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library/folders", { signal })),
  });
  const progress = useProgress();
  const seen = new Map((progress.data ?? []).map((p) => [p.library_id, p]));
  if (entries.isPending || folders.isPending) return <Loading />;
  if (!entries.data || !folders.data) {
    return (
      <ErrorState
        title="Could not load the library"
        error={entries.error ?? folders.error}
        onRetry={() => {
          void entries.refetch();
          void folders.refetch();
        }}
      />
    );
  }
  const all = folders.data;
  const at = all.find((f) => String(f.id) === params.get("folder"));
  const go = (id: number | null) => {
    setShown(TILES);
    setParams(id === null ? {} : { folder: String(id) });
  };
  // Only what is on this server can be watched. A search looks everywhere; without one, the folder
  // open now.
  const found = arrange(entries.data.filter(onServer), filter, "new").filter(
    (e) => filter.trim() !== "" || !at || e.folder_id === at.id,
  );
  const inside = filter.trim() ? [] : childrenOf(all, at?.id ?? null);
  const back = at ? `/nzb-library?folder=${at.id}` : "/nzb-library";
  return (
    <>
      <PageHeader title={at ? at.name : "Library"} />
      <SearchBox
        id="viewer-search"
        label="Search the library"
        placeholder="Search…"
        value={filter}
        onChange={(v) => {
          setShown(TILES);
          setFilter(v);
        }}
      />
      {at && !filter.trim() && (
        <nav aria-label="Folder" className={ui.actions}>
          <Button size="sm" onClick={() => go(null)}>
            Everything
          </Button>
          {pathTo(all, at.id).map((f) => (
            <Button key={f.id} size="sm" disabled={f.id === at.id} onClick={() => go(f.id)}>
              {f.name}
            </Button>
          ))}
        </nav>
      )}
      {inside.length > 0 && (
        <ul className={s.folders} aria-label="Folders">
          {inside.map((f) => (
            <li key={f.id}>
              <Button onClick={() => go(f.id)}>{f.name}</Button>
            </li>
          ))}
        </ul>
      )}
      {found.length === 0 ? (
        filter.trim() ? (
          <NoMatches onClear={() => setFilter("")} />
        ) : (
          <EmptyState title="Nothing to watch here yet">
            An admin downloads films and episodes to this server; they show up here.
          </EmptyState>
        )
      ) : (
        <ul className={s.grid} aria-label="Films and episodes">
          {found.slice(0, shown).map((e) => (
            <Tile key={e.id} entry={e} back={back} done={percent(seen.get(e.id))} />
          ))}
        </ul>
      )}
      {found.length > shown && (
        <div className={ui.loadMore}>
          <Button onClick={() => setShown(shown + TILES)}>Show more</Button>
        </div>
      )}
    </>
  );
}

function SignOut() {
  const logout = useLogout();
  const [error, setError] = useState<unknown>(null);
  return (
    <>
      <Button size="sm" variant="ghost" onClick={() => void logout().catch(setError)}>
        Sign out
      </Button>
      <ErrorText error={error} />
    </>
  );
}

export function ViewerApp({ me, children }: { me: Me; children?: ReactNode }) {
  return (
    <div className={s.shell}>
      <header className={s.bar}>
        <Link to="/" className={s.brand}>
          <Logo />
        </Link>
        <nav aria-label="Main" className={s.nav}>
          <NavLink to="/nzb-library">Library</NavLink>
          <NavLink to="/moments">Moments</NavLink>
          <NavLink to="/account">Account</NavLink>
        </nav>
        {me.kind === "user" && <SignOut />}
      </header>
      <main id="main" tabIndex={-1} className={s.main}>
        {children}
        <Suspense fallback={<Loading />}>
          <Routes>
            <Route path="nzb-library" element={<ViewerLibrary />} />
            <Route path="moments" element={<MomentsPage />} />
            <Route path="watch/library/:entry" element={<LibraryWatchPage />} />
            <Route path="watch/:id" element={<WatchPage />} />
            <Route
              path="account"
              element={
                <>
                  <PageHeader title="Account" description={`Signed in as ${me.name}.`} />
                  {me.kind === "user" ? (
                    <AccountCards name={me.name} />
                  ) : (
                    <Card>
                      <p className={ui.hint}>Your sign-in is looked after by the reverse proxy.</p>
                    </Card>
                  )}
                </>
              }
            />
            <Route path="*" element={<Navigate to="/nzb-library" replace />} />
          </Routes>
        </Suspense>
      </main>
    </div>
  );
}
