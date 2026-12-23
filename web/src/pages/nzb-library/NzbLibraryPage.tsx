/**
 * `/nzb-library`: the NZB files saved from a stream, to watch again without a search and without
 * the indexer (docs/specs/nzb-library.md).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useCallback, useId, useMemo, useState } from "react";
import { Link, useLocation, useSearchParams } from "react-router";
import { api, baseUrl, unwrap } from "../../api/client";
import { SearchBox } from "../../components/SearchBox";
import { Menu, MenuItem, MenuSeparator } from "../../components/Menu";
import {
  Button,
  buttonClass,
  Card,
  Chip,
  Confirm,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  NoMatches,
  PageHeader,
  RelTime,
  Select,
  ui,
} from "../../components/ui";
import { formatBytes, formatCount, NO_VALUE, plural } from "../../lib/format";
import { IconDialog, MoveDialog, NameDialog, PosterDialog } from "./Dialogs";
import { DragProvider, takes, useDragSource, type Dragged } from "./dnd";
import { FindDialog, findToResume } from "./Find";
import { FolderIcon } from "./FolderIcon";
import { FolderPath, FolderTiles, FolderTree, type Go } from "./Folders";
import {
  arrange,
  childrenOf,
  fits,
  loadFilter,
  MAX_DEPTH,
  NZB_FOLDERS_KEY,
  NZB_LIBRARY_KEY,
  pathTo,
  saveFilter,
  SORTS,
  subtree,
  type NzbEntry,
  type NzbFolder,
  type Sort,
} from "./model";
import s from "./NzbLibrary.module.css";
import { OwnNzbButton } from "../watch/OwnNzb";
import { posterUrl, PosterThumb } from "./Poster";
import { PROGRESS_KEY, useProgress, where, type EntryProgress } from "./progress";
import { useSendTargets } from "./sendTargets";

// Rarely opened, and drawn from a long list: its own chunk keeps the page light.
const SuggestDialog = lazy(() => import("./Suggest").then((m) => ({ default: m.SuggestDialog })));
const SendDialog = lazy(() => import("./Send").then((m) => ({ default: m.SendDialog })));
const ReplaceDialog = lazy(() => import("./Replace").then((m) => ({ default: m.ReplaceDialog })));

/** Rows shown at first and added by "Load more". */
const ROWS = 200;

/** A dialog of the page: what it works on. */
type Open =
  | { what: "rename-entry" | "move-entry" | "poster"; entry: NzbEntry }
  | { what: "new-folder"; parent: number | null }
  | { what: "suggest"; ids?: number[] }
  | { what: "find" }
  | { what: "send" | "replace"; entry: NzbEntry }
  | { what: "rename-folder" | "move-folder" | "icon"; folder: NzbFolder };

/** What the last availability check found, and the age hint (spec nzb-library.md). */
function Availability({ entry }: { entry: NzbEntry }) {
  const gone = entry.missing_articles;
  const asked = entry.checked_articles;
  return (
    <>
      {entry.availability === "ok" && (
        <Chip tone="ok" title={`${asked} articles asked about`}>
          Checked: all there
        </Chip>
      )}
      {entry.availability === "partial" && (
        <Chip tone="warn" title={`${gone} of ${asked} articles asked about are gone`}>
          Partly gone
        </Chip>
      )}
      {entry.availability === "expired" && <Chip tone="warn">Gone from Usenet</Chip>}
      {entry.beyond_retention && !entry.availability && (
        <Chip tone="warn" title={`Posted ${entry.age_days} days ago`}>
          Older than your provider keeps
        </Chip>
      )}
    </>
  );
}

const OFFLINE_ERRORS: Record<string, string> = {
  disk_full: "the disk is full",
  write_failed: "the folder is not writable",
  no_provider: "no Usenet provider can be used",
  providers_unavailable: "the providers could not be asked",
  unreadable: "the NZB cannot be read",
  files_missing: "the files are gone",
};

/** Where the entry's copy on this server stands. */
function OfflineChip({ copy }: { copy: NonNullable<NzbEntry["offline"]> }) {
  if (copy.state === "queued") return <Chip>Waiting to download</Chip>;
  if (copy.state === "downloading") {
    const percent = copy.total > 0 ? Math.floor((100 * copy.done) / copy.total) : 0;
    return <Chip>Downloading {percent}%</Chip>;
  }
  if (copy.state === "failed") {
    return (
      <Chip tone="warn">
        Download failed: {OFFLINE_ERRORS[copy.error ?? ""] ?? copy.error ?? "unknown"}
      </Chip>
    );
  }
  return copy.missing > 0 ? (
    <Chip tone="warn">
      On this server, {copy.missing} of {copy.total} articles missing
    </Chip>
  ) : (
    <Chip tone="ok">On this server · {formatBytes(copy.bytes)}</Chip>
  );
}

function Row({
  entry,
  progress,
  path,
  onRename,
  onMove,
  onPoster,
  onSuggest,
  onSend,
  onReplace,
}: {
  entry: NzbEntry;
  /** Where the viewer is in it, if they started. */
  progress?: EntryProgress;
  /** Where it sits, when the list spans several folders. */
  path?: string;
  onRename: () => void;
  onMove: () => void;
  onPoster: () => void;
  onSuggest: () => void;
  /** Absent when nothing is set up to send to. */
  onSend?: () => void;
  /** Finds another copy for an entry whose articles are gone. */
  onReplace?: () => void;
}) {
  const queryClient = useQueryClient();
  const { pathname, search } = useLocation();
  const params = { params: { path: { id: entry.id } } };
  // Asks the providers now whether the NZB is still there; the answer lands in the list at once.
  const check = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/nzb-library/{id}/check", { params: { path: { id: entry.id } } })),
    onSuccess: (next) =>
      queryClient.setQueryData<NzbEntry[]>(NZB_LIBRARY_KEY, (old) =>
        old?.map((e) => (e.id === next.id ? next : e)),
      ),
  });
  const mark = useMutation({
    mutationFn: (watched: boolean) =>
      unwrap(
        api.PUT("/api/v1/nzb-library/{id}/watched", {
          params: { path: { id: entry.id } },
          body: { watched },
        }),
      ),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: PROGRESS_KEY }),
  });
  // The address starts the stream, so a reload or a bookmark works. The folder and the sort go
  // along, for the way back; the filter stays out of the address.
  const back = search ? `?back=${encodeURIComponent(`${pathname}${search}`)}` : "";
  const watch = `/watch/library/${entry.id}${back}`;
  // Starts, retries or removes the copy on this server.
  const offline = useMutation({
    mutationFn: (keep: boolean) =>
      keep
        ? unwrap(api.PUT("/api/v1/nzb-library/{id}/offline", params))
        : unwrap(api.DELETE("/api/v1/nzb-library/{id}/offline", params)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY }),
  });
  const retry =
    entry.offline?.state === "failed" ||
    (entry.offline?.state === "done" && entry.offline.missing > 0);
  const source = useDragSource({ kind: "entry", id: entry.id, folder: entry.folder_id });
  // The row is named by the release alone; the chips and the line under it are its content.
  const nameId = useId();
  const [deleting, setDeleting] = useState(false);
  return (
    <tr className={s.row} {...source}>
      <td className={s.posterCell}>
        <button
          type="button"
          className={s.posterButton}
          onClick={onPoster}
          aria-label={`Poster of ${entry.name}`}
        >
          <PosterThumb src={posterUrl(entry)} />
        </button>
      </td>
      <th scope="row" className={s.name} aria-labelledby={nameId}>
        <span className={s.release} id={nameId}>
          {entry.name}
        </span>
        <span className={s.badges}>
          {progress?.watched && <Chip tone="ok">Watched</Chip>}
          <Availability entry={entry} />
          {entry.offline && <OfflineChip copy={entry.offline} />}
        </span>
        {/* The columns this replaces are hidden where the table is too narrow for them. */}
        <span className={s.meta}>
          {entry.indexer ?? NO_VALUE} · saved <RelTime at={entry.saved_at} empty={NO_VALUE} />
          {entry.last_played_at != null && (
            <>
              {" "}
              · watched <RelTime at={entry.last_played_at} />
            </>
          )}
        </span>
        {progress && !progress.watched && progress.seconds > 0 && (
          <span className={s.where}>{where(progress)}</span>
        )}
        {path && <span className={s.where}>{path}</span>}
      </th>
      <td className={s.wide}>{entry.indexer ?? NO_VALUE}</td>
      <td className={cx(ui.num, s.size)}>{formatBytes(entry.posted_bytes)}</td>
      <td className={s.wide}>
        <RelTime at={entry.saved_at} empty={NO_VALUE} />
      </td>
      <td className={s.wide}>
        <RelTime at={entry.last_played_at} />
      </td>
      <td className={s.actions}>
        {check.error && <ErrorText error={check.error} />}
        {mark.error && <ErrorText error={mark.error} />}
        {offline.error && <ErrorText error={offline.error} />}
        <div className={s.actionButtons}>
          <Link
            className={buttonClass("primary", "sm")}
            draggable={false}
            to={watch}
            aria-label={`Watch ${entry.name}`}
          >
            Watch
          </Link>
          <a
            className={buttonClass("secondary", "sm")}
            draggable={false}
            href={`${baseUrl()}/api/v1/nzb-library/${entry.id}/download`}
            download
            aria-label={`Download ${entry.name}`}
          >
            Download
          </a>
          {onReplace && (entry.availability === "partial" || entry.availability === "expired") && (
            <Button
              size="sm"
              onClick={onReplace}
              aria-label={`Find a replacement for ${entry.name}`}
            >
              Replace…
            </Button>
          )}
          {/* The rest sits in a menu: ten buttons a row wrapped differently in every row. Busy
              until a check answers or the progress reloads, so a second pick cannot cross it. */}
          <Menu
            align="end"
            button={{
              size: "sm",
              busy: check.isPending || mark.isPending || offline.isPending,
              "aria-label": `More actions for ${entry.name}`,
              children: "More",
            }}
          >
            <MenuItem onSelect={() => check.mutate()}>Check it is still there</MenuItem>
            <MenuItem onSelect={() => mark.mutate(!progress?.watched)}>
              {progress?.watched ? "Mark unwatched" : "Mark watched"}
            </MenuItem>
            {(!entry.offline || retry) && (
              <MenuItem onSelect={() => offline.mutate(true)}>
                {retry ? "Try the download again" : "Keep on this server"}
              </MenuItem>
            )}
            {entry.offline && (
              <MenuItem onSelect={() => offline.mutate(false)}>Remove from this server</MenuItem>
            )}
            <MenuSeparator />
            <MenuItem onSelect={onMove}>Move…</MenuItem>
            <MenuItem onSelect={onRename}>Rename…</MenuItem>
            <MenuItem onSelect={onSuggest}>Suggest a name…</MenuItem>
            {onSend && <MenuItem onSelect={onSend}>Send…</MenuItem>}
            <MenuSeparator />
            <MenuItem onSelect={() => setDeleting(true)}>Delete…</MenuItem>
          </Menu>
          <Confirm
            shown={deleting}
            onHide={() => setDeleting(false)}
            title="Delete this NZB?"
            description={`${entry.name} leaves the library, and the moments saved in it go too. You would have to find it on an indexer again.`}
            confirmLabel="Delete"
            onConfirm={() =>
              settled(unwrap(api.DELETE("/api/v1/nzb-library/{id}", params)), () =>
                queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY }),
              )
            }
          />
        </div>
      </td>
    </tr>
  );
}

/** Runs `write`, then `after` (a refetch) whether or not it worked; the write's error stays. */
async function settled(write: Promise<unknown>, after: () => Promise<unknown>): Promise<void> {
  try {
    await write;
  } finally {
    await after();
  }
}

function useMoves() {
  const queryClient = useQueryClient();
  const refresh = () => queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
  const run = async (d: Dragged, target: number | null) => {
    const path = { params: { path: { id: d.id } } };
    if (d.kind === "folder") {
      await unwrap(
        api.POST("/api/v1/nzb-library/folders/{id}/move", {
          ...path,
          body: { parent_id: target },
        }),
      );
    } else if (target !== null) {
      await unwrap(
        api.POST("/api/v1/nzb-library/{id}/move", { ...path, body: { folder_id: target } }),
      );
    }
  };
  const move = useMutation({
    mutationFn: ({ d, target }: { d: Dragged; target: number | null }) => run(d, target),
    // It lands at once, and comes back if the server refuses.
    onMutate: async ({ d, target }) => {
      await queryClient.cancelQueries({ queryKey: NZB_LIBRARY_KEY });
      if (d.kind === "entry" && target !== null) {
        queryClient.setQueryData<NzbEntry[]>(NZB_LIBRARY_KEY, (old) =>
          old?.map((e) => (e.id === d.id ? { ...e, folder_id: target } : e)),
        );
      } else if (d.kind === "folder") {
        queryClient.setQueryData<NzbFolder[]>(NZB_FOLDERS_KEY, (old) =>
          old?.map((f) => (f.id === d.id ? { ...f, parent_id: target } : f)),
        );
      }
    },
    onSettled: refresh,
  });
  return { move, run, refresh };
}

export function NzbLibraryPage() {
  const q = useQuery({
    queryKey: NZB_LIBRARY_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library", { signal })),
    // While something downloads, its progress is followed.
    refetchInterval: (query) =>
      query.state.data?.some(
        (e) => e.offline?.state === "queued" || e.offline?.state === "downloading",
      )
        ? 2000
        : false,
  });
  const foldersQuery = useQuery({
    queryKey: NZB_FOLDERS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library/folders", { signal })),
  });
  // Watching one and coming back keeps the place. The sort and the folder's id live in the address;
  // the filter holds words of release names, so it stays out of it, and out of the browser's history.
  const [params, setParams] = useSearchParams();
  const sort = SORTS.find((o) => o.value === params.get("sort"))?.value ?? "new";
  const [filter, setFilter] = useState(loadFilter);
  const narrow = (v: string) => {
    setFilter(v);
    saveFilter(v);
    setShown(ROWS);
  };
  const [shown, setShown] = useState(ROWS);
  // Back from a watch page opened out of "Search all NZBs" reopens it where it was left.
  const here = useLocation().key;
  const [open, setOpen] = useState<Open | null>(() =>
    findToResume(here) ? { what: "find" } : null,
  );
  const close = () => setOpen(null);
  const { move, run, refresh } = useMoves();
  /** A write, then the list again whatever came of it: a 404 means another tab removed it. */
  const write = (p: Promise<unknown>) => settled(p, refresh);
  const sendTargets = useSendTargets();
  const { mutate } = move;
  const onDrop = useCallback(
    (d: Dragged, target: number | null) => mutate({ d, target }),
    [mutate],
  );

  const entries = q.data ?? [];
  const watching = useProgress();
  const progressOf = new Map((watching.data ?? []).map((p) => [p.library_id, p]));
  const folders = useMemo(() => foldersQuery.data ?? [], [foldersQuery.data]);
  const unsorted = folders.find((f) => f.is_default);
  const asked = Number(params.get("folder"));
  // A folder deleted meanwhile, or none asked for, is Unsorted.
  const folder = folders.find((f) => f.id === asked) ?? unsorted;
  const filtering = filter.trim() !== "";
  const rows = arrange(
    filtering ? entries : entries.filter((e) => e.folder_id === folder?.id),
    filter,
    sort,
  );
  const counts = new Map<number, number>();
  for (const e of entries) counts.set(e.folder_id, (counts.get(e.folder_id) ?? 0) + 1);

  const address = (id: number | null, nextSort: Sort = sort) => {
    const next = new URLSearchParams();
    if (id !== null && id !== unsorted?.id) next.set("folder", String(id));
    if (nextSort !== "new") next.set("sort", nextSort);
    return next;
  };
  const go: Go = (id) => ({
    to: `?${address(id).toString()}`,
    // Choosing a folder is the end of a search across all of them.
    onClick: () => narrow(""),
  });

  const pathName = (id: number) =>
    pathTo(folders, id)
      .map((f) => f.name)
      .join(" / ");

  const failure = q.error ?? foldersQuery.error;
  let body;
  if (failure && !(q.data && foldersQuery.data)) {
    body = (
      <ErrorState
        error={failure}
        onRetry={() => {
          void q.refetch();
          void foldersQuery.refetch();
        }}
      />
    );
  } else if (!q.data || !folder) {
    body = <Loading />;
  } else {
    const inside = childrenOf(folders, folder.id);
    const within = subtree(folders, folder.id);
    const emptied = entries.filter((e) => within.includes(e.folder_id)).length;
    const list =
      entries.length === 0 ? (
        <Card>
          <EmptyState
            title="Nothing saved yet"
            action={
              <Link to="/indexers/search" className={buttonClass()}>
                Go to the manual search
              </Link>
            }
          >
            Play a release from the manual search and press Save NZB on the stream page.
          </EmptyState>
        </Card>
      ) : (
        <>
          <div className={ui.toolbar} role="toolbar" aria-label="Narrow the list">
            <SearchBox
              id="nzb-library-filter"
              label="Filter by name"
              placeholder="Name contains…"
              value={filter}
              onChange={narrow}
            />
            <label className={ui.inline}>
              <span>Sort</span>
              <Select
                value={sort}
                onChange={(e) => setParams(address(folder.id, e.target.value as Sort))}
              >
                {SORTS.map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.label}
                  </option>
                ))}
              </Select>
            </label>
            <span className={ui.hint} aria-live="polite">
              {filtering
                ? `${formatCount(rows.length)} of ${formatCount(entries.length)} entries, in all folders`
                : plural(rows.length, "entry", "entries")}
            </span>
          </div>
          {rows.length === 0 ? (
            <Card>
              {filtering ? (
                <NoMatches onClear={() => narrow("")}>Try fewer words.</NoMatches>
              ) : (
                <EmptyState title="This folder holds no NZBs">
                  Drag one from another folder onto it in the folder list.
                </EmptyState>
              )}
            </Card>
          ) : (
            <div className={cx(ui.tableWrap, s.listWrap)}>
              <table className={cx(ui.table, s.list)} aria-label="Saved NZB files">
                <thead>
                  <tr>
                    <th scope="col">
                      <span className="visually-hidden">Poster</span>
                    </th>
                    <th scope="col">Name</th>
                    <th scope="col" className={s.wide}>
                      Indexer
                    </th>
                    <th scope="col" className={ui.num}>
                      Size
                    </th>
                    <th scope="col" className={s.wide}>
                      Saved
                    </th>
                    <th scope="col" className={s.wide}>
                      Last watched
                    </th>
                    <th scope="col">
                      <span className="visually-hidden">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rows.slice(0, shown).map((e) => (
                    <Row
                      key={e.id}
                      entry={e}
                      progress={progressOf.get(e.id)}
                      path={filtering ? pathName(e.folder_id) : undefined}
                      onRename={() => setOpen({ what: "rename-entry", entry: e })}
                      onMove={() => setOpen({ what: "move-entry", entry: e })}
                      onPoster={() => setOpen({ what: "poster", entry: e })}
                      onSuggest={() => setOpen({ what: "suggest", ids: [e.id] })}
                      onReplace={() => setOpen({ what: "replace", entry: e })}
                      onSend={
                        sendTargets.any ? () => setOpen({ what: "send", entry: e }) : undefined
                      }
                    />
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {rows.length > shown && (
            <div className={s.more}>
              <Button onClick={() => setShown((n) => n + ROWS)}>Load more</Button>
            </div>
          )}
        </>
      );
    const deep = pathTo(folders, folder.id).length;
    body = (
      <DragProvider folders={folders} onDrop={onDrop}>
        <div className={s.layout}>
          <aside className={s.side} aria-label="Folders">
            <div className={s.sideHead}>
              <h2 className={s.sideTitle}>Folders</h2>
              <Button size="sm" onClick={() => setOpen({ what: "new-folder", parent: null })}>
                New folder
              </Button>
            </div>
            <FolderTree folders={folders} counts={counts} current={folder.id} go={go} />
          </aside>
          <div className={s.main}>
            <div className={s.mainHead}>
              <span className={s.mainIcon}>
                <FolderIcon folder={folder} size={24} />
              </span>
              <FolderPath folders={folders} current={folder.id} go={go} />
              <div className={s.folderActions} role="group" aria-label="This folder">
                <Button
                  size="sm"
                  disabled={deep >= MAX_DEPTH}
                  title={
                    deep >= MAX_DEPTH ? `Folders go ${MAX_DEPTH} levels deep at most` : undefined
                  }
                  onClick={() => setOpen({ what: "new-folder", parent: folder.id })}
                >
                  New subfolder
                </Button>
                <Button size="sm" onClick={() => setOpen({ what: "rename-folder", folder })}>
                  Rename folder
                </Button>
                <Button size="sm" onClick={() => setOpen({ what: "icon", folder })}>
                  Change icon
                </Button>
                {!folder.is_default && (
                  <>
                    <Button size="sm" onClick={() => setOpen({ what: "move-folder", folder })}>
                      Move folder
                    </Button>
                    <Confirm
                      trigger={
                        <Button size="sm" variant="danger">
                          Delete folder
                        </Button>
                      }
                      title="Delete this folder?"
                      description={`${folder.name}${
                        within.length > 1
                          ? ` and the ${plural(within.length - 1, "folder", "folders")} inside it`
                          : ""
                      } will be gone. ${
                        emptied > 0
                          ? `The ${plural(emptied, "NZB", "NZBs")} in there will move to ${unsorted?.name ?? "the default folder"}.`
                          : "It holds no NZBs."
                      }`}
                      confirmLabel="Delete"
                      onConfirm={async () => {
                        await write(
                          unwrap(
                            api.DELETE("/api/v1/nzb-library/folders/{id}", {
                              params: { path: { id: folder.id } },
                            }),
                          ),
                        );
                        setParams(address(folder.parent_id ?? null));
                      }}
                    />
                  </>
                )}
              </div>
            </div>
            {move.error && <ErrorText error={move.error} />}
            {!filtering && <FolderTiles folders={inside} counts={counts} go={go} />}
            {list}
          </div>
        </div>
      </DragProvider>
    );
  }

  return (
    <>
      <div className={s.top}>
        <PageHeader
          title="NZB library"
          description="Releases you saved from the stream page. Watching one needs no search and spends none of the indexer's downloads."
          actions={
            <>
              {entries.length > 0 && (
                <Button onClick={() => setOpen({ what: "suggest" })}>Suggest names</Button>
              )}
              <OwnNzbButton />
            </>
          }
        />
        {/* Also with an empty library: the manual search keeps NZBs that only this shows. */}
        <Button size="sm" className={s.findButton} onClick={() => setOpen({ what: "find" })}>
          Search all NZBs
        </Button>
      </div>
      {body}
      {open?.what === "rename-entry" && (
        <NameDialog
          title="Rename"
          initial={open.entry.name}
          onClose={close}
          save={async (name) => {
            await write(
              unwrap(
                api.PATCH("/api/v1/nzb-library/{id}", {
                  params: { path: { id: open.entry.id } },
                  body: { name },
                }),
              ),
            );
          }}
        />
      )}
      {open?.what === "send" && sendTargets.targets && (
        <Suspense fallback={null}>
          <SendDialog
            title="Send this NZB"
            targets={sendTargets.targets}
            onClose={close}
            send={(target) =>
              unwrap(
                api.POST("/api/v1/nzb-library/{id}/send", {
                  params: { path: { id: open.entry.id } },
                  body: { target },
                }),
              )
            }
          />
        </Suspense>
      )}
      {open?.what === "suggest" && (
        <Suspense fallback={null}>
          <SuggestDialog ids={open.ids} onClose={close} />
        </Suspense>
      )}
      {open?.what === "find" && <FindDialog entries={entries} folders={folders} onClose={close} />}
      {open?.what === "poster" && <PosterDialog entry={open.entry} onClose={close} />}
      {open?.what === "replace" && (
        <Suspense fallback={null}>
          <ReplaceDialog entry={open.entry} onClose={close} />
        </Suspense>
      )}
      {open?.what === "new-folder" && (
        <NameDialog
          title={open.parent === null ? "New folder" : "New subfolder"}
          action="Create folder"
          onClose={close}
          save={async (name) => {
            await write(
              unwrap(
                api.POST("/api/v1/nzb-library/folders", {
                  body: { name, parent_id: open.parent },
                }),
              ),
            );
          }}
        />
      )}
      {open?.what === "rename-folder" && (
        <NameDialog
          title="Rename folder"
          initial={open.folder.name}
          onClose={close}
          save={async (name) => {
            await write(
              unwrap(
                api.PATCH("/api/v1/nzb-library/folders/{id}", {
                  params: { path: { id: open.folder.id } },
                  body: { name },
                }),
              ),
            );
          }}
        />
      )}
      {open?.what === "move-entry" && (
        <MoveDialog
          title="Move this NZB"
          folders={folders}
          allowed={(id) =>
            takes(folders, { kind: "entry", id: open.entry.id, folder: open.entry.folder_id }, id)
          }
          onClose={close}
          move={async (target) => {
            await write(
              run({ kind: "entry", id: open.entry.id, folder: open.entry.folder_id }, target),
            );
          }}
        />
      )}
      {open?.what === "move-folder" && (
        <MoveDialog
          title="Move this folder"
          folders={folders}
          allowed={(id) => fits(folders, open.folder.id, id)}
          allowTop={open.folder.parent_id !== null}
          onClose={close}
          move={async (target) => {
            await write(run({ kind: "folder", id: open.folder.id }, target));
          }}
        />
      )}
      {open?.what === "icon" && (
        <IconDialog
          key={open.folder.id}
          folder={folders.find((f) => f.id === open.folder.id) ?? open.folder}
          onClose={close}
        />
      )}
    </>
  );
}
