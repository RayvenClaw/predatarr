/** The rows of the NZB library's list: a folder, or a saved NZB (docs/specs/nzb-library.md). */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type MouseEvent, type ReactNode } from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { api, baseUrl, unwrap } from "../../api/client";
import { ContextMenu, Menu, MenuItem, MenuSeparator } from "../../components/Menu";
import { Button, buttonClass, Chip, cx, ErrorText, RelTime, ui } from "../../components/ui";
import { formatBytes, NO_VALUE, plural } from "../../lib/format";
import { useDragSource, useDropTarget } from "./dnd";
import { FolderIcon } from "./FolderIcon";
import type { Go } from "./Folders";
import { onItsWay, onServer } from "./keep";
import {
  NZB_LIBRARY_KEY,
  watchAddress,
  type Dragged,
  type Item,
  type NzbEntry,
  type NzbFolder,
} from "./model";
import s from "./NzbLibrary.module.css";
import { posterUrl, PosterThumb } from "./Poster";
import { PROGRESS_KEY, where, type EntryProgress } from "./progress";

/** What a row knows of the selection it is part of. */
export interface Pick {
  picked: boolean;
  /** Picked together with others: its menu then speaks for all of them. */
  many: boolean;
  /** Waits to be pasted somewhere else. */
  cut: boolean;
  /** The one row Tab reaches; the arrow keys go on from it. */
  focusable: boolean;
  onPick: (how: "only" | "toggle" | "range") => void;
  pickUp: () => { what: Dragged; label: string };
  /** The menu entries for the whole selection. */
  menu: ReactNode;
}

/** What answers a click itself, so the row under it does not. */
const CONTROLS = "a, button, input, label, select, [role=menu], dialog";

/** How a click picks: a finger has no Ctrl key, so each tap adds or drops a row. */
function howPicked(e: MouseEvent): "only" | "toggle" | "range" {
  if (e.shiftKey) return "range";
  const touch = (e.nativeEvent as PointerEvent).pointerType === "touch";
  return e.ctrlKey || e.metaKey || touch ? "toggle" : "only";
}

/** What every row does: it is picked, opened, dragged and right-clicked. */
function useRow(item: Item, pick: Pick, open: () => void) {
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const source = useDragSource(
    item.kind === "folder" && item.folder.is_default ? null : pick.pickUp,
  );
  const onControl = (e: MouseEvent) => (e.target as Element).closest(CONTROLS) !== null;
  return {
    menuAt,
    closeMenu: () => setMenuAt(null),
    props: {
      className: cx(s.row, pick.picked && s.picked, pick.cut && s.cut),
      tabIndex: pick.focusable ? 0 : -1,
      "data-key": item.key,
      onClick: (e: MouseEvent) => {
        if (!onControl(e)) pick.onPick(howPicked(e));
      },
      onDoubleClick: (e: MouseEvent) => {
        if (!onControl(e)) open();
      },
      onContextMenu: (e: MouseEvent) => {
        // Shift asks for the browser's own menu, and a dialog or menu of the row is not the row.
        if (e.shiftKey || (e.target as Element).closest("[role=menu], dialog")) return;
        e.preventDefault();
        if (!pick.picked) pick.onPick("only");
        setMenuAt({ x: e.clientX, y: e.clientY });
      },
      ...source,
    },
  };
}

function PickCell({ item, pick }: { item: Item; pick: Pick }) {
  const fixed = item.kind === "folder" && item.folder.is_default;
  return (
    <td className={s.pickCell}>
      {!fixed && (
        <label className={s.pickBox}>
          <input
            type="checkbox"
            aria-label={`Select ${item.name}`}
            checked={pick.picked}
            onChange={(e) =>
              pick.onPick((e.nativeEvent as unknown as MouseEvent).shiftKey ? "range" : "toggle")
            }
          />
        </label>
      )}
    </td>
  );
}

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

export function EntryRow({
  item,
  pick,
  entry,
  progress,
  path,
  onRename,
  onMove,
  onCut,
  onDelete,
  onPoster,
  onSuggest,
  onSend,
  onReplace,
}: {
  item: Item;
  pick: Pick;
  entry: NzbEntry;
  /** Where the viewer is in it, if they started. */
  progress?: EntryProgress;
  /** Where it sits, when the list spans several folders. */
  path?: string;
  onRename: () => void;
  onMove: () => void;
  onCut: () => void;
  onDelete: () => void;
  onPoster: () => void;
  onSuggest: () => void;
  /** Absent when nothing is set up to send to. */
  onSend?: () => void;
  /** Finds another copy for an entry whose articles are gone. */
  onReplace?: () => void;
}) {
  const queryClient = useQueryClient();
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
  const watch = watchAddress(entry.id, useLocation());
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
  const here = onServer(entry);
  const navigate = useNavigate();
  const { props, menuAt, closeMenu } = useRow(item, pick, () => {
    if (here) void navigate(watch);
  });
  // The row is named by the release alone; the chips and the line under it are its content.
  const nameId = useId();
  const actions = (
    <>
      <MenuItem onSelect={() => check.mutate()}>Check it is still there</MenuItem>
      <MenuItem onSelect={() => mark.mutate(!progress?.watched)}>
        {progress?.watched ? "Mark unwatched" : "Mark watched"}
      </MenuItem>
      {(!entry.offline || retry) && (
        <MenuItem onSelect={() => offline.mutate(true)}>
          {retry ? "Try the download again" : "Download to this server"}
        </MenuItem>
      )}
      {entry.offline && (
        <MenuItem onSelect={() => offline.mutate(false)}>Remove from this server</MenuItem>
      )}
      <MenuSeparator />
      <MenuItem onSelect={onMove}>Move…</MenuItem>
      <MenuItem onSelect={onCut}>Cut</MenuItem>
      <MenuItem onSelect={onRename}>Rename…</MenuItem>
      <MenuItem onSelect={onSuggest}>Suggest a name…</MenuItem>
      {onSend && <MenuItem onSelect={onSend}>Send…</MenuItem>}
      <MenuSeparator />
      <MenuItem onSelect={onDelete}>Delete…</MenuItem>
    </>
  );
  return (
    <tr {...props}>
      <PickCell item={item} pick={pick} />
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
          {here ? (
            <Link
              className={buttonClass("primary", "sm")}
              draggable={false}
              to={watch}
              aria-label={`Watch ${entry.name}`}
            >
              Watch
            </Link>
          ) : (
            <Button
              variant="primary"
              size="sm"
              busy={offline.isPending}
              disabled={onItsWay(entry)}
              title={
                onItsWay(entry)
                  ? "It can be watched once it is on this server."
                  : "Download to this server, to watch it here"
              }
              aria-label={`Download ${entry.name} to this server`}
              onClick={() => offline.mutate(true)}
            >
              Download
            </Button>
          )}
          <a
            className={buttonClass("secondary", "sm")}
            draggable={false}
            href={`${baseUrl()}/api/v1/nzb-library/${entry.id}/download`}
            download
            aria-label={`Download the NZB file of ${entry.name}`}
          >
            NZB file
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
            {actions}
          </Menu>
          {menuAt && (
            <ContextMenu at={menuAt} label={`Actions for ${entry.name}`} onClose={closeMenu}>
              {pick.many ? pick.menu : actions}
            </ContextMenu>
          )}
        </div>
      </td>
    </tr>
  );
}

/** What a folder holds, everything in the folders inside it included. */
export interface Holds {
  nzbs: number;
  folders: number;
  bytes: number;
}

/** A folder in the list: it opens, and takes what is dropped on it. */
export function FolderRow({
  item,
  pick,
  folder,
  holds,
  path,
  go,
  onOpen,
  onRename,
  onIcon,
  onMove,
  onCut,
  onDelete,
}: {
  item: Item;
  pick: Pick;
  folder: NzbFolder;
  holds: Holds;
  path?: string;
  go: Go;
  onOpen: () => void;
  onRename: () => void;
  onIcon: () => void;
  onMove: () => void;
  onCut: () => void;
  onDelete: () => void;
}) {
  const { props, menuAt, closeMenu } = useRow(item, pick, onOpen);
  const target = useDropTarget(folder.id);
  const nameId = useId();
  const actions = (
    <>
      <MenuItem onSelect={onOpen}>Open</MenuItem>
      <MenuSeparator />
      {!folder.is_default && (
        <>
          <MenuItem onSelect={onMove}>Move…</MenuItem>
          <MenuItem onSelect={onCut}>Cut</MenuItem>
        </>
      )}
      <MenuItem onSelect={onRename}>Rename…</MenuItem>
      <MenuItem onSelect={onIcon}>Change icon…</MenuItem>
      {!folder.is_default && (
        <>
          <MenuSeparator />
          <MenuItem onSelect={onDelete}>Delete…</MenuItem>
        </>
      )}
    </>
  );
  return (
    <tr
      {...props}
      className={cx(props.className, target.over && s.dropping)}
      data-folder-row={folder.name}
      {...target.props}
      // With a modifier a click on the name picks the folder, as anywhere else on the row.
      onClickCapture={(e) => {
        if (!(e.ctrlKey || e.metaKey || e.shiftKey)) return;
        if (folder.is_default || !(e.target as Element).closest("a")) return;
        e.preventDefault();
        e.stopPropagation();
        pick.onPick(howPicked(e));
      }}
    >
      <PickCell item={item} pick={pick} />
      <td className={s.posterCell}>
        <span className={s.folderCell}>
          <FolderIcon folder={folder} size={28} />
        </span>
      </td>
      <th scope="row" className={s.name} aria-labelledby={nameId}>
        <Link className={s.folderName} id={nameId} draggable={false} {...go(folder.id)}>
          {folder.name}
        </Link>
        <span className={s.where}>
          {plural(holds.nzbs, "NZB", "NZBs")}
          {holds.folders > 0 && ` · ${plural(holds.folders, "folder", "folders")}`}
        </span>
        {path && <span className={s.where}>{path}</span>}
      </th>
      <td className={s.wide} />
      <td className={cx(ui.num, s.size)}>
        {holds.bytes > 0 ? formatBytes(holds.bytes) : NO_VALUE}
      </td>
      <td className={s.wide} />
      <td className={s.wide} />
      <td className={s.actions}>
        <div className={s.actionButtons}>
          <Menu
            align="end"
            button={{
              size: "sm",
              "aria-label": `More actions for folder ${folder.name}`,
              children: "More",
            }}
          >
            {actions}
          </Menu>
          {menuAt && (
            <ContextMenu
              at={menuAt}
              label={`Actions for folder ${folder.name}`}
              onClose={closeMenu}
            >
              {pick.many ? pick.menu : actions}
            </ContextMenu>
          )}
        </div>
      </td>
    </tr>
  );
}
