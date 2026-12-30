import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import {
  Button,
  buttonClass,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  PageHeader,
  RelTime,
  Skeleton,
  Skeletons,
  cx,
  ui,
} from "../../components/ui";
import {
  formatBytes,
  formatCalendarDate,
  formatDate,
  NO_VALUE,
  formatEpisode,
  label,
  plural,
  STATUS_LABEL,
} from "../../lib/format";
import { StatusChip } from "../../components/StatusChips";
import { OriginalLanguage } from "../../components/OriginalLanguage";
import { useClock } from "../../lib/clock";
import {
  RATING_LABEL,
  bySeason,
  channels,
  externalLinks,
  imageUrl,
  progress,
  ratingText,
  runtimeText,
  statusLabel,
  type LibraryDetail,
  type LibraryEpisode,
  type LibraryFile,
} from "./model";
import { differenceText, seasonDifferences, type Difference } from "./season";
import { DubsPanel } from "./DubsPanel";
import { GroupHuntButton } from "../findings/GroupHunt";
import { skippedText, useItemAction } from "../findings/actions";
import { libraryKeys, refreshTitle, useLibraryTitle } from "./queries";
import s from "./Library.module.css";
import { seasonTitle } from "../../lib/format";
import { appName, appOf, capital, hasSeasons, isMain, isWorks } from "../../lib/apps";

/** What a page shows is read again from the *arr once it is older than this. */
const STALE_AFTER = 600;

const CRUMBS = [{ label: "Library", to: "/library" }];

/** A card with a heading and, beside it, its actions. */
function Panel({
  title,
  actions,
  children,
}: {
  title: string;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <Card aria-label={title}>
      <div className={ui.cardHeader}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>{title}</h2>
        {actions}
      </div>
      {children}
    </Card>
  );
}

function FindingChip({ status, itemId }: { status: string | null | undefined; itemId: number }) {
  if (!status) return null;
  return (
    <Link
      to={`/findings?item=${itemId}`}
      className={s.findingLink}
      aria-label={`${label(STATUS_LABEL, status)}, open in Findings`}
    >
      <StatusChip status={status} />
    </Link>
  );
}

/** A file's media info, as the *arr's file details show it. */
function FileFacts({ f }: { f: LibraryFile }) {
  const video = [
    f.video_codec,
    f.media_resolution,
    f.video_dynamic_range,
    f.video_bit_depth && `${f.video_bit_depth}-bit`,
  ]
    .filter(Boolean)
    .join(" · ");
  const audio = [f.audio_codec, channels(f.audio_channels), f.audio_languages]
    .filter(Boolean)
    .join(" · ");
  const rows: [string, string | null | undefined][] = [
    ["File", f.relative_path],
    ["Size", formatBytes(f.size)],
    ["Quality", f.quality],
    ["Video", video],
    ["Audio", audio],
    ["Subtitles", f.subtitles],
    ["Languages", f.languages.join(", ")],
    ["Run time", f.run_time],
    ["Release group", f.release_group],
    ["Release", f.scene_name],
    ["Edition", f.edition],
    ["Custom format score", f.custom_format_score == null ? null : String(f.custom_format_score)],
    [
      "Cutoff",
      f.cutoff_not_met == null ? null : f.cutoff_not_met ? "Not met: an upgrade is allowed" : "Met",
    ],
    ["Added", f.date_added ? formatDate(f.date_added) : null],
  ];
  return (
    <dl className={s.facts}>
      {rows
        .filter(([, v]) => v)
        .map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd className={k === "File" || k === "Release" ? s.mono : undefined}>{v}</dd>
          </div>
        ))}
    </dl>
  );
}

function EpisodeRow({
  e,
  file,
  differs,
  now,
  numbered,
}: {
  e: LibraryEpisode;
  file: LibraryFile | undefined;
  differs: Difference[] | undefined;
  now: number;
  /** Episodes have a number and air; scenes, albums and books come out. */
  numbered: boolean;
}) {
  const [open, setOpen] = useState(false);
  const aired = e.air_date != null && e.air_date <= now;
  const state = file ? (
    <span className={s.quality}>{file.quality}</span>
  ) : !aired ? (
    <span className={s.muted}>{e.air_date ? (numbered ? "Not aired" : "Not out yet") : "TBA"}</span>
  ) : e.monitored ? (
    <span className={s.missingText}>Missing</span>
  ) : (
    <span className={s.muted}>No&nbsp;file</span>
  );
  return (
    <>
      <tr className={cx(!e.monitored && s.unmonitoredRow)}>
        {numbered && <td className={s.num}>{e.episode}</td>}
        <td>
          {file ? (
            <button
              type="button"
              className={s.episodeToggle}
              aria-expanded={open}
              onClick={() => setOpen(!open)}
            >
              {e.title || formatEpisode(e.season, e.episode)}
            </button>
          ) : (
            e.title || formatEpisode(e.season, e.episode)
          )}
          {!e.monitored && <span className={s.muted}> · unmonitored</span>}
        </td>
        <td className={s.nowrap}>{e.air_date ? formatDate(e.air_date) : NO_VALUE}</td>
        <td>{state}</td>
        <td className={s.nowrap}>{file ? formatBytes(file.size) : ""}</td>
        <td>
          <FindingChip status={e.status} itemId={e.item_id} />
        </td>
      </tr>
      {differs && (
        <tr className={s.differsRow}>
          {numbered && <td />}
          <td colSpan={5}>
            <div className={s.differs}>Differs from the season: {differenceText(differs)}</div>
          </td>
        </tr>
      )}
      {open && file && (
        <tr className={s.fileRow}>
          {numbered && <td />}
          <td colSpan={5}>
            <FileFacts f={file} />
          </td>
        </tr>
      )}
    </>
  );
}

/** A closed season holds no rows until it is opened: long series have thousands, rarely looked at. */
function Season({
  open,
  summary,
  children,
}: {
  open: boolean;
  summary: ReactNode;
  children: () => ReactNode;
}) {
  const [opened, setOpened] = useState(open);
  return (
    <details
      className={s.season}
      open={open}
      onToggle={(e) => {
        if (e.currentTarget.open) setOpened(true);
      }}
    >
      <summary>{summary}</summary>
      {opened && children()}
    </details>
  );
}

/** What a hunt can act on: below its target, or without a file. */
const needsFix = (status: string | null | undefined) =>
  status === "violation" || status === "missing";

/** Hunt the title: a movie's own search, or season searches for a series' episodes. */
function HuntTitle({ d }: { d: LibraryDetail }) {
  const action = useItemAction();
  const [note, setNote] = useState("");
  // An album and a book are searched one by one, seasons with one search each.
  if (d.media === "series")
    return d.episodes.some((e) => needsFix(e.status)) ? (
      <GroupHuntButton
        instanceId={d.instance_id}
        seriesArrId={d.arr_id}
        season={null}
        title={d.title}
      />
    ) : null;
  const id = d.item_id;
  if (!id || !needsFix(d.item_status)) return null;
  return (
    <>
      <Button
        size="sm"
        variant="primary"
        busy={action.isPending}
        title="Manual hunts still obey the search limits."
        onClick={() => {
          setNote("");
          action.mutate(
            { action: "hunt", ids: [id] },
            {
              onSuccess: (n) =>
                setNote(
                  n > 0 ? "Hunt queued. It still obeys the search limits." : skippedText("hunt", 1),
                ),
            },
          );
        }}
      >
        Hunt now
      </Button>
      <span className={ui.hint} role="status">
        {note}
      </span>
      <ErrorText error={action.error} />
    </>
  );
}

/** The manual search of every indexer for this title; it starts as the page opens. */
function searchLink(d: LibraryDetail): string {
  const movie = d.media === "movie";
  const q = movie && d.year ? `${d.title} ${d.year}` : d.title;
  // The search's own kinds are movies and series: anything else is searched everywhere.
  const kind = !isMain(d.instance_kind) ? "any" : movie ? "movie" : "tv";
  return `/indexers/search?${new URLSearchParams({ q, kind }).toString()}`;
}

function Seasons({ d }: { d: LibraryDetail }) {
  const now = useClock() / 1000;
  const files = new Map(d.files.map((f) => [f.id, f]));
  const seasons = new Map(d.seasons.map((x) => [x.number, x]));
  const app = appOf(d.instance_kind);
  const works = isWorks(d.instance_kind);
  // Without numbers to go by, the newest stand first.
  const numbered = d.instance_kind === "sonarr";
  const groups = bySeason(
    numbered
      ? d.episodes
      : [...d.episodes].sort(
          (a, b) => b.season - a.season || (b.air_date ?? Infinity) - (a.air_date ?? Infinity),
        ),
  );
  if (groups.length === 0) {
    return (
      <Panel title={capital(app.items)}>
        <p className={s.muted}>
          {app.name} has listed no {app.items} for this {app.title} yet.
        </p>
      </Panel>
    );
  }
  // The newest regular season starts open; specials and older seasons are a click away.
  const openSeason = groups.find(([n]) => n > 0)?.[0] ?? groups[0]?.[0];
  return (
    <section className={s.seasons} aria-label={works ? capital(app.items) : "Seasons"}>
      {groups.map(([number, episodes]) => {
        const info = seasons.get(number);
        const have = episodes.filter((e) => e.file_id != null).length;
        const size = episodes.reduce(
          (sum, e) => sum + (e.file_id != null ? (files.get(e.file_id)?.size ?? 0) : 0),
          0,
        );
        const title = works ? capital(app.items) : seasonTitle(number);
        // Specials come from anywhere: nothing is usual among them.
        const differences = number === 0 || works ? null : seasonDifferences(episodes, files);
        const odd = episodes.filter((e) => e.file_id != null && differences?.has(e.file_id)).length;
        const wanted =
          info?.episode_count ??
          episodes.filter((e) => e.monitored && e.air_date != null && e.air_date <= now).length;
        const p = progress({
          file_count: have,
          wanted_count: wanted,
          // Said once, below, whatever the count.
          monitored: true,
        });
        return (
          <Season
            key={number}
            open={number === openSeason}
            summary={
              <>
                <span className={s.seasonTitle}>{title}</span>
                <span className={s.seasonMeta}>
                  {p.text}
                  {size > 0 && ` · ${formatBytes(size)}`}
                  {info && !info.monitored && " · unmonitored"}
                  {odd > 0 && (
                    <>
                      {" "}
                      <Chip tone="warn" icon="!">
                        {plural(odd, `${app.item} differs`, `${app.items} differ`)}
                      </Chip>
                    </>
                  )}
                </span>
                <span className={cx(s.bar, s.seasonBar, s[`bar-${p.tone}`])} aria-hidden="true">
                  <span style={{ width: `${Math.round(p.share * 100)}%` }} />
                </span>
              </>
            }
          >
            {() => (
              <>
                {hasSeasons(d.instance_kind) && episodes.some((e) => needsFix(e.status)) && (
                  <div className={cx(ui.actions, s.seasonActions)}>
                    <GroupHuntButton
                      instanceId={d.instance_id}
                      seriesArrId={d.arr_id}
                      season={number}
                      title={d.title}
                    />
                  </div>
                )}
                <div className={ui.tableWrap}>
                  <table className={cx(ui.table, s.episodes)} aria-label={title}>
                    <thead>
                      <tr>
                        {numbered && <th scope="col">#</th>}
                        <th scope="col">Title</th>
                        <th scope="col">{numbered ? "Air date" : "Released"}</th>
                        <th scope="col">File</th>
                        <th scope="col">Size</th>
                        <th scope="col">Finding</th>
                      </tr>
                    </thead>
                    <tbody>
                      {episodes.map((e) => (
                        <EpisodeRow
                          key={e.arr_id}
                          e={e}
                          file={e.file_id != null ? files.get(e.file_id) : undefined}
                          differs={e.file_id != null ? differences?.get(e.file_id) : undefined}
                          now={now}
                          numbered={numbered}
                        />
                      ))}
                    </tbody>
                  </table>
                </div>
              </>
            )}
          </Season>
        );
      })}
    </section>
  );
}

function MovieFile({ d }: { d: LibraryDetail }) {
  const file = d.files[0];
  return (
    <Panel
      title="File"
      actions={d.item_id ? <FindingChip status={d.item_status} itemId={d.item_id} /> : undefined}
    >
      {file ? (
        <FileFacts f={file} />
      ) : (
        <p className={s.muted}>
          {d.monitored
            ? `${appName(d.instance_kind)} has no file for this movie yet.`
            : `No file, and ${appName(d.instance_kind)} does not look for one (unmonitored).`}
        </p>
      )}
    </Panel>
  );
}

function Hero({ d }: { d: LibraryDetail }) {
  const [posterFailed, setPosterFailed] = useState(false);
  const [fanartFailed, setFanartFailed] = useState(false);
  const fanart = d.images.fanart;
  const poster = d.images.poster;
  const p = progress(d);
  const facts = [
    d.year,
    runtimeText(d.runtime),
    d.certification,
    d.studio,
    statusLabel(d.status),
    d.media === "series" && d.seasons.filter((x) => x.number > 0).length
      ? plural(d.seasons.filter((x) => x.number > 0).length, "season")
      : null,
  ].filter(Boolean);
  return (
    <section className={s.hero} aria-label="Overview">
      {fanart && !fanartFailed && (
        <img
          className={s.backdrop}
          src={imageUrl(d.id, "fanart", fanart)}
          alt=""
          decoding="async"
          onError={() => setFanartFailed(true)}
        />
      )}
      <div className={s.heroBody}>
        {poster && !posterFailed ? (
          <img
            className={s.heroPoster}
            src={imageUrl(d.id, "poster", poster)}
            alt={`Poster for ${d.title}`}
            decoding="async"
            onError={() => setPosterFailed(true)}
          />
        ) : (
          <div
            className={cx(s.heroPoster, s.noCover)}
            role="img"
            aria-label={`No poster for ${d.title}`}
          >
            {d.title.slice(0, 1)}
          </div>
        )}
        <div className={s.heroText}>
          <p className={s.heroFacts}>{facts.join(" · ")}</p>
          {d.genres.length > 0 && (
            <ul className={s.genres} aria-label="Genres">
              {d.genres.map((g) => (
                <li key={g}>
                  <Link to={`/library?genre=${encodeURIComponent(g)}`}>{g}</Link>
                </li>
              ))}
            </ul>
          )}
          {d.ratings.length > 0 && (
            <ul className={s.ratings} aria-label="Ratings">
              {d.ratings.map((r) => (
                <li key={r.source}>
                  <span>{RATING_LABEL[r.source] ?? r.source}</span> <strong>{ratingText(r)}</strong>
                </li>
              ))}
            </ul>
          )}
          {d.overview && <p className={s.overview}>{d.overview}</p>}
          <div className={s.heroStatus}>
            <span className={cx(s.bar, s.heroBar, s[`bar-${p.tone}`])} aria-hidden="true">
              <span style={{ width: `${Math.round(p.share * 100)}%` }} />
            </span>
            <span>
              {p.text}
              {d.size_on_disk > 0 && ` · ${formatBytes(d.size_on_disk)}`}
            </span>
          </div>
        </div>
      </div>
    </section>
  );
}

/** Air times, shown in the reader's zone. The other dates are calendar days. */
const INSTANTS = new Set(["Last aired", "Next airing"]);

function Facts({ d }: { d: LibraryDetail }) {
  const app = appName(d.instance_kind);
  const dates: [string, number | null | undefined][] =
    d.media === "movie"
      ? [
          ["In cinemas", d.in_cinemas],
          ["Digital release", d.digital_release],
          ["Physical release", d.physical_release],
        ]
      : [
          ["First aired", d.first_aired],
          ["Last aired", d.last_aired],
          ["Next airing", d.next_airing],
        ];
  const links = externalLinks(d);
  return (
    <Panel title="Details">
      <dl className={s.facts}>
        <div>
          <dt>Instance</dt>
          <dd>{d.instance_name === app ? app : `${d.instance_name} (${app})`}</dd>
        </div>
        <div>
          <dt>Monitored</dt>
          <dd>{d.monitored ? "Yes" : "No"}</dd>
        </div>
        {d.quality_profile && (
          <div>
            <dt>Quality profile</dt>
            <dd>{d.quality_profile.name}</dd>
          </div>
        )}
        <div>
          <dt>{d.targets.length > 1 ? "Targets" : "Target"}</dt>
          <dd>
            {d.targets.length === 0
              ? "none"
              : d.targets.map((t, i) => (
                  <span key={t.id}>
                    {i > 0 && ", "}
                    <Link to={`/targets/${t.id}`}>{t.name}</Link>
                  </span>
                ))}
            {" · "}
            <Link
              to={`/instances/${d.instance_id}?tab=assignments`}
              aria-label="Change which target applies"
              title={`${app}'s tags decide which target applies.`}
            >
              Change
            </Link>
          </dd>
        </div>
        {d.series_type && (
          <div>
            <dt>Series type</dt>
            <dd>{d.series_type}</dd>
          </div>
        )}
        {!isWorks(d.instance_kind) && (
          <div>
            <dt>Original language</dt>
            <dd>
              {d.original_language ?? "unknown"}
              {d.original_override && d.original_language ? " (reported)" : ""}{" "}
              <OriginalLanguage
                target={{ title: d.id }}
                override={d.original_override}
                series={d.media === "series"}
              />
            </dd>
          </div>
        )}
        {d.original_title && d.original_title !== d.title && (
          <div>
            <dt>Original title</dt>
            <dd>{d.original_title}</dd>
          </div>
        )}
        {d.collection && (
          <div>
            <dt>Collection</dt>
            <dd>
              <Link to={`/film-series?${new URLSearchParams({ q: d.collection }).toString()}`}>
                {d.collection}
              </Link>
            </dd>
          </div>
        )}
        {dates
          .filter(([, at]) => at)
          .map(([k, at]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd>{INSTANTS.has(k) ? formatDate(at) : formatCalendarDate(at)}</dd>
            </div>
          ))}
        {d.added_at ? (
          <div>
            <dt>Added</dt>
            <dd>{formatDate(d.added_at)}</dd>
          </div>
        ) : null}
        {d.path && (
          <div>
            <dt>Path</dt>
            <dd className={s.mono}>{d.path}</dd>
          </div>
        )}
        {d.tags.length > 0 && (
          <div>
            <dt>Tags</dt>
            <dd>{d.tags.map((t) => t.name).join(", ")}</dd>
          </div>
        )}
        {d.alternate_titles.length > 0 && (
          <div>
            <dt>Also known as</dt>
            <dd>{d.alternate_titles.join(" · ")}</dd>
          </div>
        )}
        {links.length > 0 && (
          <div>
            <dt>Links</dt>
            <dd className={s.links}>
              {links.map(([name, href]) => (
                <a key={name} href={href} target="_blank" rel="noopener noreferrer">
                  {name}
                </a>
              ))}
            </dd>
          </div>
        )}
      </dl>
    </Panel>
  );
}

/**
 * One page per title. The route stays the same from one title to the next (the quick jump goes
 * straight there), so the key is what drops the last title's refresh, failed images and errors.
 */
export function TitlePage() {
  const id = useParams().id;
  return <Title key={id} id={Number(id)} />;
}

function Title({ id }: { id: number }) {
  const valid = Number.isSafeInteger(id) && id > 0;
  const q = useLibraryTitle(valid ? id : 0);
  const qc = useQueryClient();
  const now = useClock() / 1000;
  const [refreshing, setRefreshing] = useState(false);
  const [refreshError, setRefreshError] = useState<unknown>(null);
  const asked = useRef(false);

  const refresh = () => {
    setRefreshing(true);
    setRefreshError(null);
    void refreshTitle(id)
      // The worker reads it within seconds; a live event refreshes the page too.
      .then(() =>
        setTimeout(() => void qc.invalidateQueries({ queryKey: libraryKeys.title(id) }), 4_000),
      )
      .catch(setRefreshError)
      .finally(() => setTimeout(() => setRefreshing(false), 4_000));
  };

  const d = q.data;
  const stale = !!d && (d.fresh_at == null || now - d.fresh_at > STALE_AFTER);
  // Read an old page again from the *arr once, quietly: a paused instance just keeps what it has.
  useEffect(() => {
    if (!stale || asked.current) return;
    asked.current = true;
    refreshTitle(id)
      .then(() =>
        setTimeout(() => void qc.invalidateQueries({ queryKey: libraryKeys.title(id) }), 4_000),
      )
      .catch(() => {});
  }, [stale, id, qc]);

  if (!valid || (q.error instanceof ApiError && q.error.status === 404 && !d)) {
    return (
      <>
        <PageHeader title="Title not found" crumbs={CRUMBS} />
        <Card>
          <EmptyState
            title="No title has this address"
            action={
              <Link className={buttonClass()} to="/library">
                All titles
              </Link>
            }
          >
            It may have left the library.
          </EmptyState>
        </Card>
      </>
    );
  }
  if (q.isError && !d) {
    return (
      <>
        <PageHeader title="Library title" crumbs={CRUMBS} />
        <ErrorState
          title="Could not load this title"
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      </>
    );
  }
  if (!d) {
    return (
      <>
        <PageHeader title="Loading…" crumbs={CRUMBS} />
        <Skeletons label="Loading the title…">
          <Skeleton height="18rem" />
          <Skeleton height="12rem" />
        </Skeletons>
      </>
    );
  }
  const app = appName(d.instance_kind);
  return (
    <>
      <PageHeader
        title={d.title}
        crumbs={CRUMBS}
        description={
          <>
            Read from {app} <RelTime at={d.fresh_at} empty="not yet" />.
          </>
        }
        actions={
          <>
            <HuntTitle d={d} />
            <Link className={buttonClass("secondary", "sm")} to={searchLink(d)}>
              Search releases
            </Link>
            <Button size="sm" busy={refreshing} onClick={refresh}>
              Refresh
            </Button>
            {d.arr_url && (
              <a
                className={buttonClass("secondary", "sm")}
                href={d.arr_url}
                target="_blank"
                rel="noopener noreferrer"
              >
                Open in {app}
              </a>
            )}
          </>
        }
      />
      {refreshError ? <ErrorText error={refreshError} /> : null}
      <Hero d={d} />
      <div className={s.detailGrid}>
        <div className={s.detailMain}>
          {d.media === "movie" ? <MovieFile d={d} /> : <Seasons d={d} />}
          {isMain(d.instance_kind) && <DubsPanel id={id} />}
        </div>
        <Facts d={d} />
      </div>
    </>
  );
}
