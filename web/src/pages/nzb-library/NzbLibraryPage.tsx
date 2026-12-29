/**
 * `/nzb-library`: the NZB files saved from a search or added by hand. One that was downloaded to
 * this server can be watched (docs/specs/nzb-library.md).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { LibraryBig } from "lucide-react";
import { lazy, Suspense, useEffect, useEffectEvent, useMemo, useRef, useState } from "react";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import { SearchBox } from "../../components/SearchBox";
import { Menu, MenuItem, MenuSeparator } from "../../components/Menu";
import { ToastProvider, useToast } from "../../components/Toast";
import {
  Button,
  buttonClass,
  Card,
  Confirm,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  NoMatches,
  PageHeader,
  Select,
  ui,
} from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import { IconDialog, MoveDialog, NameDialog, PosterDialog } from "./Dialogs";
import { DragProvider, takes } from "./dnd";
import { FindDialog, findToResume } from "./Find";
import { FolderIcon } from "./FolderIcon";
import { FolderPath, FolderTree, type Go } from "./Folders";
import {
  arrange,
  childrenOf,
  countText,
  draggedOf,
  entryItem,
  folderItem,
  itemsText,
  loadFilter,
  MAX_DEPTH,
  movesBack,
  named,
  NZB_FOLDERS_KEY,
  NZB_LIBRARY_KEY,
  pathTo,
  saveFilter,
  SORTS,
  subtree,
  watchAddress,
  type Dragged,
  type Item,
  type NzbEntry,
  type NzbFolder,
  type Sort,
} from "./model";
import s from "./NzbLibrary.module.css";
import { onItsWay, onServer } from "./keep";
import { OwnNzbButton } from "./OwnNzb";
import { useProgress } from "./progress";
import { EntryRow, FolderRow, type Holds, type Pick } from "./Rows";
import { SelectionBar } from "./SelectionBar";
import { useSelection } from "./selection";
import { useSendTargets } from "./sendTargets";

// Rarely opened, and drawn from a long list: its own chunk keeps the page light.
const SuggestDialog = lazy(() => import("./Suggest").then((m) => ({ default: m.SuggestDialog })));
const SendDialog = lazy(() => import("./Send").then((m) => ({ default: m.SendDialog })));
const ReplaceDialog = lazy(() => import("./Replace").then((m) => ({ default: m.ReplaceDialog })));

/** Rows shown at first and added by "Load more". */
const ROWS = 200;

/** A dialog of the page: what it works on. */
type Open =
  | { what: "rename-entry" | "poster"; entry: NzbEntry }
  | { what: "move" | "delete"; items: Item[] }
  | { what: "new-folder"; parent: number | null }
  | { what: "suggest"; ids?: number[] }
  | { what: "find" }
  | { what: "send" | "replace"; entry: NzbEntry }
  | { what: "rename-folder" | "icon"; folder: NzbFolder };

/** Runs `write`, then `after` (a refetch) whether or not it worked; the write's error stays. */
async function settled(write: Promise<unknown>, after: () => Promise<unknown>): Promise<void> {
  try {
    await write;
  } finally {
    await after();
  }
}

type Step = { what: Dragged; target: number | null };

/** Moves a selection. It lands at once, and comes back if the server refuses. */
function useMoves() {
  const queryClient = useQueryClient();
  const refresh = () => queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
  const move = useMutation({
    // One step for a move; putting it back takes one for each folder something came from.
    mutationFn: async (steps: Step[]) => {
      for (const { what, target } of steps) {
        await unwrap(
          api.POST("/api/v1/nzb-library/move", {
            body: {
              entries: what.entries.map((e) => e.id),
              folders: what.folders.map((f) => f.id),
              target,
            },
          }),
        );
      }
    },
    onMutate: async (steps) => {
      await queryClient.cancelQueries({ queryKey: NZB_LIBRARY_KEY });
      for (const { what, target } of steps) {
        const entries = new Set(what.entries.map((e) => e.id));
        const folders = new Set(what.folders.map((f) => f.id));
        if (target !== null && entries.size > 0) {
          queryClient.setQueryData<NzbEntry[]>(NZB_LIBRARY_KEY, (old) =>
            old?.map((e) => (entries.has(e.id) ? { ...e, folder_id: target } : e)),
          );
        }
        if (folders.size > 0) {
          queryClient.setQueryData<NzbFolder[]>(NZB_FOLDERS_KEY, (old) =>
            old?.map((f) => (folders.has(f.id) ? { ...f, parent_id: target } : f)),
          );
        }
      }
    },
    onSettled: refresh,
  });
  return { move, refresh };
}

/** What deleting `items` does, for the confirmation. */
function deleteText(
  items: Item[],
  folders: NzbFolder[],
  entries: NzbEntry[],
  unsorted: string,
): { title: string; description: string } {
  const what = draggedOf(items);
  const [first] = items;
  const text: string[] = [];
  if (what.entries.length > 0) {
    text.push(
      items.length === 1 && first
        ? `${first.name} leaves the library, and the moments saved in it go too. You would have to find it on an indexer again.`
        : `${plural(what.entries.length, "NZB leaves", "NZBs leave")} the library, and the moments saved in them go too. You would have to find them on an indexer again.`,
    );
  }
  if (what.folders.length > 0) {
    const within = new Set(what.folders.flatMap((f) => subtree(folders, f.id)));
    const chosen = new Set(what.entries.map((e) => e.id));
    const inner = within.size - what.folders.length;
    const left = entries.filter((e) => within.has(e.folder_id) && !chosen.has(e.id)).length;
    const names =
      what.folders.length === 1
        ? items.find((i) => i.kind === "folder")?.name
        : plural(what.folders.length, "folder", "folders");
    text.push(
      `${names}${inner > 0 ? ` and the ${plural(inner, "folder", "folders")} inside` : ""} will be gone.`,
      left > 0
        ? `The ${plural(left, "NZB", "NZBs")} in there will move to ${unsorted}.`
        : what.folders.length === 1
          ? "It holds no NZBs."
          : "They hold no NZBs.",
    );
  }
  const title =
    items.length === 1
      ? `Delete this ${first?.kind === "folder" ? "folder" : "NZB"}?`
      : `Delete ${itemsText(items)}?`;
  return { title, description: text.join(" ") };
}

/** Where typing belongs to a field, a menu or a dialog, and not to the list. */
const TYPING =
  "input:not([type=checkbox]), textarea, select, [contenteditable], [role=menu], dialog";

export function NzbLibraryPage() {
  return (
    <ToastProvider>
      <Library />
    </ToastProvider>
  );
}

function Library() {
  const q = useQuery({
    queryKey: NZB_LIBRARY_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library", { signal })),
    // While something downloads, its progress is followed.
    refetchInterval: (query) => (query.state.data?.some(onItsWay) ? 2000 : false),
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
  const location = useLocation();
  const navigate = useNavigate();
  const here = location.key;
  const [open, setOpen] = useState<Open | null>(() =>
    findToResume(here) ? { what: "find" } : null,
  );
  const close = () => {
    setOpen(null);
    // The dialog has shown it.
    if (move.isError) move.reset();
  };
  const { move, refresh } = useMoves();
  const toast = useToast();
  /** A write, then the list again whatever came of it: a 404 means another tab removed it. */
  const write = (p: Promise<unknown>) => settled(p, refresh);
  const sendTargets = useSendTargets();

  const entries = q.data ?? [];
  const watching = useProgress();
  const progressOf = new Map((watching.data ?? []).map((p) => [p.library_id, p]));
  const folders = useMemo(() => foldersQuery.data ?? [], [foldersQuery.data]);
  const unsorted = folders.find((f) => f.is_default);
  const asked = params.get("folder");
  const atTop = asked === "top";
  // A folder deleted meanwhile, or none asked for, is Unsorted.
  const folder = atTop ? undefined : (folders.find((f) => f.id === Number(asked)) ?? unsorted);
  const filtering = filter.trim() !== "";
  const rows = arrange(
    filtering ? entries : entries.filter((e) => e.folder_id === folder?.id),
    filter,
    sort,
  );
  const inside = filtering
    ? folders.filter((f) => named(f.name, filter))
    : childrenOf(folders, folder?.id ?? null);
  // One list as in a file browser: folders first, then the NZBs.
  const items = [...inside.map(folderItem), ...rows.map(entryItem)];
  const counts = new Map<number, number>();
  const sizes = new Map<number, number>();
  for (const e of entries) {
    counts.set(e.folder_id, (counts.get(e.folder_id) ?? 0) + 1);
    sizes.set(e.folder_id, (sizes.get(e.folder_id) ?? 0) + e.posted_bytes);
  }
  const holdsOf = (id: number): Holds => {
    const within = subtree(folders, id);
    const sum = (of: Map<number, number>) => within.reduce((n, f) => n + (of.get(f) ?? 0), 0);
    return { nzbs: sum(counts), folders: within.length - 1, bytes: sum(sizes) };
  };

  // Unsorted neither moves nor goes away, so there is nothing to pick it for.
  const order = items.filter((i) => i.kind === "entry" || !i.folder.is_default).map((i) => i.key);
  const pickable = order.length;
  const selection = useSelection(filtering ? "filter" : String(folder?.id ?? "top"), order);
  const picked = items.filter((i) => selection.keys.has(i.key));
  // What was cut waits here until it is pasted, across folders.
  const [cut, setCut] = useState<Item[]>([]);
  const cutKeys = new Set(cut.map((i) => i.key));
  const pasteTo = folder?.id ?? null;
  const canPaste = cut.length > 0 && !filtering && takes(folders, draggedOf(cut), pasteTo);

  const [undoable, setUndoable] = useState<Step[] | null>(null);
  const undo = (steps: Step[]) => {
    setUndoable(null);
    move.mutate(steps, { onSuccess: () => toast("Moved back.") });
  };
  const nameOf = (id: number | null) =>
    id === null ? "the top level" : (folders.find((f) => f.id === id)?.name ?? "the folder");
  const moveTo = async (what: Dragged, target: number | null) => {
    // What sits there already stays out of it, and out of the way back.
    const moving = {
      entries: what.entries.filter((e) => e.folder !== target),
      folders: what.folders.filter((f) => f.parent !== target),
    };
    await move.mutateAsync([{ what: moving, target }]);
    const back = movesBack(moving);
    setUndoable(back);
    setCut([]);
    selection.clear();
    toast(
      <span className={s.moved}>
        Moved {countText(moving)} to {nameOf(target)}.
        <Button size="sm" onClick={() => undo(back)}>
          Undo
        </Button>
      </span>,
    );
  };
  /** For a drop or a paste: the page shows the reason of a move that was refused. */
  const drop = (what: Dragged, target: number | null) => void moveTo(what, target).catch(() => {});

  const address = (id: number | "top", nextSort: Sort = sort) => {
    const next = new URLSearchParams();
    if (id !== unsorted?.id) next.set("folder", String(id));
    if (nextSort !== "new") next.set("sort", nextSort);
    return next;
  };
  const go: Go = (id) => ({
    to: `?${address(id).toString()}`,
    // Choosing a folder is the end of a search across all of them.
    onClick: () => narrow(""),
  });
  const openFolder = (id: number | "top") => {
    narrow("");
    setParams(address(id));
  };

  const ask = {
    move: (which: Item[]) => setOpen({ what: "move", items: which }),
    delete: (which: Item[]) => setOpen({ what: "delete", items: which }),
    cut: (which: Item[]) => setCut(which),
    rename: (i: Item) =>
      setOpen(
        i.kind === "folder"
          ? { what: "rename-folder", folder: i.folder }
          : { what: "rename-entry", entry: i.entry },
      ),
    suggest: (which: Item[]) =>
      setOpen({ what: "suggest", ids: draggedOf(which).entries.map((e) => e.id) }),
  };
  const remove = async (which: Item[]) => {
    const what = draggedOf(which);
    const ids = what.folders.map((f) => f.id);
    await write(
      unwrap(
        api.POST("/api/v1/nzb-library/delete", {
          body: { entries: what.entries.map((e) => e.id), folders: ids },
        }),
      ),
    );
    setCut([]);
    // What was moved may be what is gone.
    setUndoable(null);
    if (folder && ids.includes(folder.id)) setParams(address(folder.parent_id ?? "top"));
  };

  const list = useRef<HTMLTableSectionElement>(null);
  const onKey = useEffectEvent((e: KeyboardEvent) => {
    const at = e.target instanceof Element ? e.target : document.body;
    if (e.defaultPrevented || at.closest(TYPING) || document.querySelector("dialog[open]")) return;
    const mod = e.ctrlKey || e.metaKey;
    const row = at.matches("[data-key]")
      ? items.find((i) => i.key === at.getAttribute("data-key"))
      : undefined;
    const act = (): (() => void) | undefined => {
      if (mod && !e.shiftKey && !e.altKey) {
        // Text marked on the page is what a cut or copy is about.
        const text = window.getSelection()?.isCollapsed === false;
        if (e.key === "a" && items.length > 0) return selection.all;
        if (e.key === "x" && picked.length > 0 && !text) return () => setCut(picked);
        if (e.key === "v" && canPaste) return () => drop(draggedOf(cut), pasteTo);
        if (e.key === "z" && undoable && !move.isPending) return () => undo(undoable);
        return undefined;
      }
      if (e.altKey) {
        if (e.key !== "ArrowUp" || !folder) return undefined;
        return () => openFolder(folder.parent_id ?? "top");
      }
      if (e.key === "Escape" && cut.length > 0) return () => setCut([]);
      if (e.key === "Escape" && picked.length > 0) return selection.clear;
      if (e.key === "Delete" && picked.length > 0) return () => ask.delete(picked);
      const [one] = picked;
      if (e.key === "F2" && one && picked.length === 1) return () => ask.rename(one);
      if (!row) return undefined;
      if (e.key === " ") return () => selection.toggle(row.key);
      if (e.key === "Enter") {
        // What is not on this server has nothing to open.
        if (row.kind === "entry" && !onServer(row.entry)) return undefined;
        return () =>
          row.kind === "folder"
            ? openFolder(row.folder.id)
            : void navigate(watchAddress(row.entry.id, location));
      }
      const steps = { ArrowUp: -1, ArrowDown: 1, Home: -Infinity, End: Infinity }[e.key];
      if (steps === undefined) return undefined;
      return () => {
        const drawn = [...(list.current?.querySelectorAll<HTMLElement>("[data-key]") ?? [])];
        const from = drawn.indexOf(at as HTMLElement);
        const next = drawn[Math.max(0, Math.min(drawn.length - 1, from + steps))];
        const key = next?.dataset.key;
        if (!next || !key) return;
        next.focus();
        if (e.shiftKey) selection.rangeTo(key);
        else selection.only(key);
      };
    };
    const run = act();
    if (!run) return;
    e.preventDefault();
    run();
  });
  useEffect(() => {
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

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
  } else if (!q.data || !(folder ?? atTop)) {
    body = <Loading />;
  } else {
    const pickOf = (i: Item, n: number): Pick => {
      const is = selection.keys.has(i.key);
      return {
        picked: is,
        many: is && picked.length > 1,
        cut: cutKeys.has(i.key),
        focusable: drawn.some((d) => d.key === selection.cursor)
          ? selection.cursor === i.key
          : n === 0,
        onPick: (how) => {
          if (i.kind === "folder" && i.folder.is_default) return;
          if (how === "only") selection.only(i.key);
          else if (how === "toggle") selection.toggle(i.key);
          else selection.rangeTo(i.key);
        },
        // Dragging one of the selection takes all of it; any other row is picked by dragging it.
        pickUp: () => {
          const which = is ? picked : [i];
          if (!is) selection.only(i.key);
          return { what: draggedOf(which), label: itemsText(which) };
        },
        menu: (
          <>
            <MenuItem onSelect={() => ask.move(picked)}>Move {itemsText(picked)}…</MenuItem>
            <MenuItem onSelect={() => ask.cut(picked)}>Cut</MenuItem>
            {picked.some((p) => p.kind === "entry") && (
              <MenuItem onSelect={() => ask.suggest(picked)}>Suggest names…</MenuItem>
            )}
            <MenuSeparator />
            <MenuItem onSelect={() => ask.delete(picked)}>Delete…</MenuItem>
          </>
        ),
      };
    };
    const drawn = items.slice(0, shown);
    const content =
      entries.length === 0 && items.length === 0 ? (
        <Card>
          <EmptyState
            title="Nothing saved yet"
            action={
              <Link to="/indexers/search" className={buttonClass()}>
                Go to the manual search
              </Link>
            }
          >
            Download a release to this server from the manual search, or add an NZB of your own.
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
                onChange={(e) => setParams(address(folder?.id ?? "top", e.target.value as Sort))}
              >
                {SORTS.map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.label}
                  </option>
                ))}
              </Select>
            </label>
            <span className={ui.hint} aria-live="polite">
              {filtering &&
                `${formatCount(rows.length)} of ${formatCount(entries.length)} entries, in all folders`}
            </span>
          </div>
          {(items.length > 0 || cut.length > 0) && (
            <SelectionBar
              picked={picked}
              total={items.length}
              bytes={picked.reduce(
                (n, i) =>
                  n + (i.kind === "entry" ? i.entry.posted_bytes : holdsOf(i.folder.id).bytes),
                0,
              )}
              all={selection.keys.size > 0 && selection.keys.size === pickable}
              cut={cut}
              busy={move.isPending}
              canPaste={canPaste}
              onAll={() => (selection.keys.size === pickable ? selection.clear() : selection.all())}
              onClear={selection.clear}
              onMove={() => ask.move(picked)}
              onCut={() => ask.cut(picked)}
              onSuggest={() => ask.suggest(picked)}
              onDelete={() => ask.delete(picked)}
              onPaste={() => drop(draggedOf(cut), pasteTo)}
              onCancelCut={() => setCut([])}
            />
          )}
          {items.length === 0 ? (
            <Card>
              {filtering ? (
                <NoMatches onClear={() => narrow("")}>Try fewer words.</NoMatches>
              ) : (
                <EmptyState title="This folder is empty">
                  Drag NZBs from another folder onto it in the folder list, or cut them there and
                  paste them here.
                </EmptyState>
              )}
            </Card>
          ) : (
            <div className={cx(ui.tableWrap, s.listWrap)}>
              <table className={cx(ui.table, s.list)} aria-label="Saved NZB files">
                <thead>
                  <tr>
                    <th scope="col">
                      <span className="visually-hidden">Select</span>
                    </th>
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
                <tbody ref={list}>
                  {drawn.map((i, n) => {
                    const shared = {
                      item: i,
                      pick: pickOf(i, n),
                      onRename: () => ask.rename(i),
                      onMove: () => ask.move([i]),
                      onCut: () => ask.cut([i]),
                      onDelete: () => ask.delete([i]),
                    };
                    if (i.kind === "folder") {
                      const up = i.folder.parent_id;
                      return (
                        <FolderRow
                          key={i.key}
                          {...shared}
                          folder={i.folder}
                          holds={holdsOf(i.folder.id)}
                          path={filtering && up != null ? pathName(up) : undefined}
                          go={go}
                          onOpen={() => openFolder(i.folder.id)}
                          onIcon={() => setOpen({ what: "icon", folder: i.folder })}
                        />
                      );
                    }
                    const e = i.entry;
                    return (
                      <EntryRow
                        key={i.key}
                        {...shared}
                        entry={e}
                        progress={progressOf.get(e.id)}
                        path={filtering ? pathName(e.folder_id) : undefined}
                        onPoster={() => setOpen({ what: "poster", entry: e })}
                        onSuggest={() => ask.suggest([i])}
                        onReplace={() => setOpen({ what: "replace", entry: e })}
                        onSend={
                          sendTargets.any ? () => setOpen({ what: "send", entry: e }) : undefined
                        }
                      />
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
          {items.length > shown && (
            <div className={s.more}>
              <Button onClick={() => setShown((n) => n + ROWS)}>Load more</Button>
            </div>
          )}
        </>
      );
    const deep = folder ? pathTo(folders, folder.id).length : 0;
    body = (
      <DragProvider folders={folders} onDrop={drop}>
        <div className={s.layout}>
          <aside className={s.side} aria-label="Folders">
            <div className={s.sideHead}>
              <h2 className={s.sideTitle}>Folders</h2>
              <Button size="sm" onClick={() => setOpen({ what: "new-folder", parent: null })}>
                New folder
              </Button>
            </div>
            <FolderTree folders={folders} counts={counts} current={folder?.id ?? null} go={go} />
          </aside>
          <div className={s.main}>
            <div className={s.mainHead}>
              <span className={s.mainIcon}>
                {folder ? (
                  <FolderIcon folder={folder} size={24} />
                ) : (
                  <LibraryBig size={24} aria-hidden="true" />
                )}
              </span>
              <FolderPath folders={folders} current={folder?.id ?? null} go={go} />
              {folder && (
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
                  <Menu align="end" button={{ size: "sm", children: "Folder options" }}>
                    <MenuItem onSelect={() => setOpen({ what: "rename-folder", folder })}>
                      Rename folder…
                    </MenuItem>
                    <MenuItem onSelect={() => setOpen({ what: "icon", folder })}>
                      Change icon…
                    </MenuItem>
                    {!folder.is_default && (
                      <>
                        <MenuItem onSelect={() => ask.move([folderItem(folder)])}>
                          Move folder…
                        </MenuItem>
                        <MenuSeparator />
                        <MenuItem onSelect={() => ask.delete([folderItem(folder)])}>
                          Delete folder…
                        </MenuItem>
                      </>
                    )}
                  </Menu>
                </div>
              )}
            </div>
            {move.error && open === null && <ErrorText error={move.error} />}
            {content}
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
          description="Releases you saved. Download one to this server to watch it, or to get its videos, pictures and other files."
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
      {open?.what === "move" && (
        <MoveDialog
          title={
            open.items.length === 1
              ? `Move this ${open.items[0]?.kind === "folder" ? "folder" : "NZB"}`
              : `Move ${itemsText(open.items)}`
          }
          what={draggedOf(open.items)}
          folders={folders}
          onClose={close}
          move={(target) => moveTo(draggedOf(open.items), target)}
          create={async (name, parent) => {
            const made = await unwrap(
              api.POST("/api/v1/nzb-library/folders", { body: { name, parent_id: parent } }),
            );
            await refresh();
            return made.id;
          }}
        />
      )}
      {open?.what === "delete" && (
        <Confirm
          shown
          onHide={close}
          {...deleteText(open.items, folders, entries, unsorted?.name ?? "the default folder")}
          confirmLabel="Delete"
          onConfirm={() => remove(open.items)}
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
