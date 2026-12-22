import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Fragment, lazy, Suspense, useState } from "react";
import { useNavigate } from "react-router";
import { api, baseUrl, unwrap } from "../../api/client";
import { Button, Chip, ErrorText, RelTime, cx, ui } from "../../components/ui";
import { formatBytes, formatCount, NO_VALUE, formatEpisode } from "../../lib/format";
import { askOf, canLoad, PictureStrip, tokenOf, type Ask, type Pictures } from "./releaseImages";
import { COLUMNS, type Column } from "./searchColumns";
import type { Dir, FoundRelease, SortKey } from "./searchModel";
import { useSendTargets } from "../nzb-library/sendTargets";
import { saveOrigin } from "../watch/origin";
import { fetchPlayer, keepStarted } from "../watch/start";
import s from "./Search.module.css";

// Rarely opened: its own chunk, shared with the NZB library.
const SendDialog = lazy(() =>
  import("../nzb-library/Send").then((m) => ({ default: m.SendDialog })),
);

const CATEGORY: Record<string, string> = {
  movies: "Movies",
  tv: "TV",
  audio: "Audio",
  pc: "PC",
  console: "Console",
  xxx: "XXX",
  books: "Books",
  other: "Other",
};

const CODEC: Record<string, string> = {
  h264: "H.264",
  h265: "H.265",
  xvid: "XviD",
  mpeg2: "MPEG-2",
  vc1: "VC-1",
};

/** The names the filter panel gives the audio formats (`audio_label` on the server). */
const AUDIO: Record<string, string> = {
  atmos: "Atmos",
  truehd: "TrueHD",
  ddp: "DD+",
  opus: "Opus",
};

/** The names the filter panel gives the sources (`source_label` on the server). */
const SOURCE: Record<string, string> = {
  remux: "Remux",
  bluray: "BluRay",
  "web-dl": "WEB-DL",
  webrip: "WEBRip",
  hdtv: "HDTV",
  dvd: "DVD",
  telesync: "Telesync",
  cam: "CAM",
  vhs: "VHS",
};

const dash = <span className={s.none}>{NO_VALUE}</span>;

const upper = (v: string | null | undefined) => (v ? v.toUpperCase() : dash);

/**
 * Marks a cell that holds only a dash. A table needs the cell; a card (a narrow page shows each
 * release as one) leaves it out.
 */
const none = (v: unknown) => (v === null || v === undefined || v === "" ? "" : undefined);

function number(n: number | null | undefined) {
  return n === null || n === undefined ? dash : formatCount(n);
}

/** Season and episode of a title as `S01E02` (or `S01` for a whole season). */
export function episodeTag(r: FoundRelease): string | null {
  const { season, episode } = r.parsed;
  if (season === null || season === undefined) return null;
  return formatEpisode(season, episode);
}

/** A release name that wraps after its dots, dashes and underscores, not inside a word. */
function Name({ text }: { text: string }) {
  return text.split(/(?<=[._-])/).map((part, i) => (
    <Fragment key={i}>
      {i > 0 && <wbr />}
      {part}
    </Fragment>
  ));
}

function Title({ r }: { r: FoundRelease }) {
  const tag = episodeTag(r);
  const flags = r.parsed.flags;
  return (
    <>
      {r.info_url ? (
        <a href={r.info_url} target="_blank" rel="noopener noreferrer nofollow">
          <Name text={r.title} />
        </a>
      ) : (
        <Name text={r.title} />
      )}
      {(r.passworded || tag || flags.length > 0 || r.copies.length > 0 || r.watched) && (
        <>
          {" "}
          <span className={s.badges}>
            {r.passworded && (
              <Chip tone="warn" title="The indexer says this release is password protected.">
                Password
              </Chip>
            )}
            {r.watched && (
              <Chip tone="ok" title="You marked this film or episode watched.">
                Watched
              </Chip>
            )}
            {r.copies.length > 0 && (
              <Chip
                tone="neutral"
                title={`Also on ${r.copies.map((c) => c.indexer).join(", ")}. Play falls back to them.`}
              >
                on {r.copies.length + 1} indexers
              </Chip>
            )}
            {tag && <span className={s.flag}>{tag}</span>}
            {flags.map((f) => (
              <span key={f} className={s.flag}>
                {f.toUpperCase()}
              </span>
            ))}
          </span>
        </>
      )}
    </>
  );
}

const ACTION_ICON = {
  pictures: "M4 5h16v14H4zM4 15l4-4 4 4 3-3 5 5M15 9.5h.01",
  download: "M12 4v11M7 11l5 5 5-5M5 20h14",
  magnet: "M6 4v8a6 6 0 0 0 12 0V4h-4v8a2 2 0 0 1-4 0V4zM6 8h4M14 8h4",
  details: "M14 5h5v5M19 5l-8 8M10 5H5v14h14v-5",
  send: "M5 12h14M13 6l6 6-6 6",
};

function ActionIcon({ name }: { name: keyof typeof ACTION_ICON }) {
  return (
    <svg
      className={s.icon}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={ACTION_ICON[name]} />
    </svg>
  );
}

const actionLink = cx(ui.button, ui.ghost, ui.sm, ui.iconButton);

/** What the rows share: the pictures of the page and the chosen releases. */
interface RowTools {
  searchId?: string | null;
  pictures?: Pictures;
  chosen?: ReadonlyMap<number, Ask>;
  onChoose?: (r: FoundRelease, on: boolean) => void;
}

function Actions({ r, searchId, pictures }: { r: FoundRelease } & RowTools) {
  const navigate = useNavigate();
  const token = tokenOf(r.download);
  // The same release on other indexers: the stream falls back to them in this order.
  const alternates = r.copies.flatMap((c) => {
    const t = tokenOf(c.download);
    return t ? [{ indexer: c.indexer_id, token: t }] : [];
  });
  const sendTargets = useSendTargets();
  const [sending, setSending] = useState(false);
  const queryClient = useQueryClient();
  const play = useMutation({
    onMutate: fetchPlayer,
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/stream", {
          body: { indexer: r.indexer_id, token: token ?? "", alternates: alternates.slice(0, 4) },
        }),
      ),
    onSuccess: (stream) => {
      // For "Try another copy" on the watch page: which search and row this is.
      if (searchId) saveOrigin(stream.id, { search: searchId, row: r.id, tried: [] });
      keepStarted(queryClient, stream);
      void navigate(`/watch/${encodeURIComponent(stream.id)}`);
    },
  });
  return (
    <>
      <div className={s.actions}>
        {r.protocol === "usenet" && token && (
          <Button
            size="sm"
            icon
            busy={play.isPending}
            onClick={() => play.mutate()}
            title="Play"
            aria-label={`Play ${r.title}`}
          >
            {!play.isPending && (
              <svg
                className={cx(s.icon, s.playIcon)}
                viewBox="0 0 24 24"
                fill="currentColor"
                aria-hidden="true"
              >
                <path d="M8 5.5v13a1 1 0 0 0 1.5.86l11-6.5a1 1 0 0 0 0-1.72l-11-6.5A1 1 0 0 0 8 5.5z" />
              </svg>
            )}
            <span className={s.actionText}>Play</span>
          </Button>
        )}
        {pictures && askOf(r) && canLoad(pictures.stateOf(r)) && (
          <Button
            size="sm"
            icon
            disabled={pictures.loading}
            onClick={() => {
              const ask = askOf(r);
              if (ask) pictures.load([ask]);
            }}
            title="Load the pictures in its NZB"
            aria-label={`Load pictures of ${r.title}`}
          >
            <ActionIcon name="pictures" />
          </Button>
        )}
        {r.download && (
          <a
            className={actionLink}
            href={`${baseUrl()}${r.download}`}
            download
            title="Download"
            aria-label={`Download ${r.title}`}
          >
            <ActionIcon name="download" />
            <span className={s.actionText}>Download</span>
          </a>
        )}
        {r.protocol === "usenet" && token && sendTargets.any && (
          <Button
            size="sm"
            icon
            onClick={() => setSending(true)}
            title="Send to a download client"
            aria-label={`Send ${r.title}`}
          >
            <ActionIcon name="send" />
          </Button>
        )}
        {r.magnet_url && (
          <a
            className={actionLink}
            href={r.magnet_url}
            title="Magnet link"
            aria-label={`Magnet link for ${r.title}`}
          >
            <ActionIcon name="magnet" />
          </a>
        )}
        {r.info_url && (
          <a
            className={actionLink}
            href={r.info_url}
            target="_blank"
            rel="noopener noreferrer nofollow"
            title="Details"
            aria-label={`Details of ${r.title}`}
          >
            <ActionIcon name="details" />
          </a>
        )}
      </div>
      {play.error && (
        <div className={s.playError}>
          <ErrorText error={play.error} />
        </div>
      )}
      {sending && token && sendTargets.targets && (
        <Suspense fallback={null}>
          <SendDialog
            title="Send this release"
            targets={sendTargets.targets}
            onClose={() => setSending(false)}
            send={(target) =>
              unwrap(
                api.POST("/api/v1/search/send", {
                  body: { indexer: r.indexer_id, token, target },
                }),
              )
            }
          />
        </Suspense>
      )}
    </>
  );
}

function Cell({ column, r, ...tools }: { column: Column; r: FoundRelease } & RowTools) {
  const p = r.parsed;
  switch (column.key) {
    case "title": {
      const { chosen, onChoose, pictures } = tools;
      return (
        <th scope="row" className={cx(s.title, s.stickyCol)}>
          {chosen && onChoose && askOf(r) && (
            <input
              type="checkbox"
              className={s.pick}
              checked={chosen.has(r.id)}
              onChange={(e) => onChoose(r, e.target.checked)}
              aria-label={`Choose ${r.title}`}
            />
          )}
          <Title r={r} />
          {pictures && <PictureStrip state={pictures.stateOf(r)} title={r.title} />}
        </th>
      );
    }
    case "indexer":
      return (
        <td className={cx(s.clip, s.from)} title={r.indexer}>
          {r.indexer}
        </td>
      );
    case "age":
      return (
        <td className={cx(s.nowrap, s.age)}>
          <RelTime at={r.published} empty={NO_VALUE} />
        </td>
      );
    case "size":
      return <td className={cx(s.num, s.strong, s.size)}>{formatBytes(r.size)}</td>;
    case "resolution":
      return (
        <td className={cx(s.nowrap, !!p.resolution && s.strong)} data-empty={none(p.resolution)}>
          {p.resolution ? `${p.resolution}p` : dash}
        </td>
      );
    case "source":
      return (
        <td className={s.nowrap} data-empty={none(p.source)}>
          {p.source ? (SOURCE[p.source] ?? upper(p.source)) : dash}
        </td>
      );
    case "codec":
      return (
        <td className={s.nowrap} data-empty={none(p.codec)}>
          {p.codec ? (CODEC[p.codec] ?? upper(p.codec)) : dash}
        </td>
      );
    case "audio":
      return (
        <td className={s.nowrap} data-empty={none(p.audio)}>
          {p.audio ? (AUDIO[p.audio] ?? upper(p.audio)) : dash}
        </td>
      );
    case "group":
      return (
        <td className={s.clip} title={p.group ?? undefined} data-empty={none(p.group)}>
          {p.group ?? dash}
        </td>
      );
    case "category":
      return (
        <td className={s.nowrap} data-empty={none(r.category)}>
          {r.category ? (CATEGORY[r.category] ?? r.category) : dash}
        </td>
      );
    case "grabs":
      return (
        <td className={s.num} data-label={column.label} data-empty={none(r.grabs)}>
          {number(r.grabs)}
        </td>
      );
    case "peers":
      return (
        <td className={s.num} data-label={column.label} data-empty={none(r.seeders)}>
          {r.seeders === null || r.seeders === undefined
            ? dash
            : `${formatCount(r.seeders)}${r.peers === null || r.peers === undefined ? "" : ` / ${formatCount(r.peers)}`}`}
        </td>
      );
    case "flags":
      return (
        <td className={s.flagsCell}>
          <Flags r={r} />
        </td>
      );
    case "files":
      return (
        <td className={s.num} data-label={column.label} data-empty={none(r.files)}>
          {number(r.files)}
        </td>
      );
    case "languages":
      return (
        <td data-empty={none(p.languages.length || null)}>
          {p.languages.length ? p.languages.join(", ") : dash}
        </td>
      );
    case "year":
      return (
        <td className={s.num} data-empty={none(p.year)}>
          {p.year ?? dash}
        </td>
      );
    default:
      return (
        <td className={cx(s.get, s.stickyEnd)}>
          <Actions r={r} searchId={tools.searchId} pictures={tools.pictures} />
        </td>
      );
  }
}

/** How long a seed time is, in the biggest whole unit. */
function seedTime(seconds: number): string {
  if (seconds >= 86_400 && seconds % 86_400 === 0) return `${seconds / 86_400} d`;
  if (seconds >= 3_600) return `${Math.round(seconds / 3_600)} h`;
  return `${Math.max(1, Math.round(seconds / 60))} min`;
}

/** A factor as the trackers write it: 0.5 is "50%", 2 is "×2". */
const factor = (n: number) => (n < 1 ? `${Math.round(n * 100)}%` : `×${n}`);

/** The indexer's flags of a release as badges: freeleech, the volume factors, ratio, seed time, tags. */
function Flags({ r }: { r: FoundRelease }) {
  const shown = [
    r.freeleech && (
      <Chip key="free" tone="ok" title="The download does not count toward your ratio.">
        Freeleech
      </Chip>
    ),
    !r.freeleech && r.download_factor != null && r.download_factor !== 1 && (
      <Chip key="down" tone="outline" title="How much of the download counts toward your ratio.">
        Download {factor(r.download_factor)}
      </Chip>
    ),
    r.upload_factor != null && r.upload_factor !== 1 && (
      <Chip key="up" tone="outline" title="How much of the upload counts toward your ratio.">
        Upload {factor(r.upload_factor)}
      </Chip>
    ),
    r.min_ratio != null && r.min_ratio > 0 && (
      <Chip key="ratio" tone="outline" title="The ratio the tracker asks you to reach.">
        Ratio {r.min_ratio}
      </Chip>
    ),
    r.min_seed_time != null && r.min_seed_time > 0 && (
      <Chip key="seed" tone="outline" title="How long the tracker asks you to seed.">
        Seed {seedTime(r.min_seed_time)}
      </Chip>
    ),
    ...r.tags
      .filter((t) => t !== "freeleech" || !r.freeleech)
      .map((t) => (
        <Chip key={`t:${t}`} tone="neutral">
          {t}
        </Chip>
      )),
  ].filter(Boolean);
  return shown.length ? <span className={s.flags}>{shown}</span> : dash;
}

function aria(
  column: Column,
  sort: SortKey,
  dir: Dir,
): "ascending" | "descending" | "none" | undefined {
  if (!column.sort) return undefined;
  if (column.sort !== sort) return "none";
  return dir === "asc" ? "ascending" : "descending";
}

/** The page of releases as a table whose headers sort it. */
export function ResultsTable({
  releases,
  columns,
  sort,
  dir,
  onSort,
  busy,
  ...tools
}: {
  releases: FoundRelease[];
  /** The keys of the columns shown. */
  columns: readonly string[];
  sort: SortKey;
  dir: Dir;
  onSort: (column: Column) => void;
  busy: boolean;
} & RowTools) {
  const shown = COLUMNS.filter((c) => columns.includes(c.key));
  return (
    <div className={s.tableScroll} aria-busy={busy || undefined}>
      <table className={cx(ui.table, s.table)} aria-label="Search results">
        <thead>
          <tr>
            {shown.map((c) => (
              <th
                key={c.key}
                scope="col"
                aria-sort={aria(c, sort, dir)}
                className={cx(
                  c.key === "title" && s.stickyCol,
                  c.key === "actions" && s.stickyEnd,
                  c.numeric && s.numHead,
                )}
              >
                {c.sort ? (
                  <button
                    type="button"
                    className={s.sortButton}
                    onClick={() => onSort(c)}
                    title={`Sort by ${c.label.toLowerCase()}`}
                  >
                    {c.label}
                    <span className={s.arrow} aria-hidden="true">
                      {c.sort === sort ? (dir === "asc" ? "▲" : "▼") : ""}
                    </span>
                  </button>
                ) : c.key === "actions" ? (
                  <span className="visually-hidden">Actions</span>
                ) : (
                  c.label
                )}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {releases.map((r) => (
            <tr key={r.id}>
              {shown.map((c) => (
                <Cell key={c.key} column={c} r={r} {...tools} />
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
