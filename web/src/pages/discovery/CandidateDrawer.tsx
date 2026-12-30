import { useId, useState, type ReactNode } from "react";
import { useInstances } from "../../api/queries";
import {
  Alert,
  Button,
  Chip,
  Dialog,
  ErrorState,
  ErrorText,
  Field,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  ui,
} from "../../components/ui";
import { formatCount, label, plural, NO_VALUE } from "../../lib/format";
import {
  CONFIDENCE_LABEL,
  FORMAT_LABEL,
  SITE_NAME,
  NATIVE_LANG,
  STATE_LABEL,
  STATE_TONE,
  VIA_LABEL,
  WARNING_TEXT,
  formatPartialDate,
  mappingText,
  planArr,
  planText,
  reasonText,
  type CandidateDetail,
} from "./model";
import { useCandidate, useDiscoveryAction, useMovieSuggestions, useSuggestions } from "./queries";
import s from "./Discovery.module.css";

/** The proxied cover, or a placeholder (no cover, or the proxy refused it). */
export function Cover({
  id,
  has,
  title,
  small = false,
}: {
  id: number;
  has: boolean;
  title: string;
  small?: boolean;
}) {
  const [failed, setFailed] = useState(false);
  const cls = small ? s.coverSmall : s.cover;
  if (!has || failed) {
    return (
      <div className={`${cls} ${s.coverEmpty}`} role="img" aria-label={`No cover for ${title}`}>
        <span aria-hidden="true">✦</span>
      </div>
    );
  }
  return (
    <img
      className={cls}
      // Relative to <base href>; the server fetches only fixed image hosts.
      src={`api/v1/discovery/candidates/${id}/cover`}
      alt={`Cover of ${title}`}
      loading="lazy"
      onError={() => setFailed(true)}
    />
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className={s.section}>
      <h3>{title}</h3>
      {children}
    </section>
  );
}

/** The largest TVDB or TMDB id the server takes (`i32::MAX`). */
const ID_MAX = 2_147_483_647;

const SOURCE_NAMES: [keyof CandidateDetail["evidence"], string][] = [
  ["manual", "Picked by hand"],
  ["arm", "ARM"],
  ["kometa", "Kometa Anime-IDs"],
  ["fribb", "Fribb anime-lists"],
];

/** The sources of a film's TMDB id (Kometa's list has none). */
const MOVIE_SOURCE_NAMES: [keyof NonNullable<CandidateDetail["evidence"]["movie"]>, string][] = [
  ["manual", "Picked by hand"],
  ["arm", "ARM"],
  ["fribb", "Fribb anime-lists"],
];

function MapPicker({ detail }: { detail: CandidateDetail }) {
  const instances = useInstances();
  const sonarrs = (instances.data ?? []).filter((i) => i.kind === "sonarr");
  const [instanceId, setInstanceId] = useState<number>(detail.decision?.instance_id ?? 0);
  const chosen = instanceId || sonarrs[0]?.id || 0;
  const [asked, setAsked] = useState(false);
  const suggestions = useSuggestions(detail.anilist_id, chosen, asked);
  const [tvdb, setTvdb] = useState("");
  const [season, setSeason] = useState("");
  const action = useDiscoveryAction();
  const tvdbId = Number(tvdb);
  const seasonNo = season === "" ? null : Number(season);
  const valid =
    Number.isInteger(tvdbId) &&
    tvdbId > 0 &&
    tvdbId <= ID_MAX &&
    (seasonNo === null || (Number.isInteger(seasonNo) && seasonNo >= 0 && seasonNo <= 1000));

  return (
    <div className={s.mapPicker}>
      {instances.isError && !instances.data && (
        <ErrorState stale error={instances.error} onRetry={() => void instances.refetch()} />
      )}
      {sonarrs.length > 1 && (
        <Field label="Look up in">
          {(p) => (
            <Select {...p} value={chosen} onChange={(e) => setInstanceId(Number(e.target.value))}>
              {sonarrs.map((i) => (
                <option key={i.id} value={i.id}>
                  {i.name}
                </option>
              ))}
            </Select>
          )}
        </Field>
      )}
      {/* Again after a failure (the lookup allows one a second) or for a fresh answer. */}
      <Button
        size="sm"
        disabled={!chosen}
        busy={suggestions.isFetching}
        onClick={() => (asked ? void suggestions.refetch() : setAsked(true))}
      >
        Find on TVDB by title
      </Button>
      {suggestions.isError && <ErrorText error={suggestions.error} />}
      {suggestions.data && suggestions.data.length === 0 && (
        <span className={ui.hint}>Sonarr found nothing for this title.</span>
      )}
      {suggestions.data && suggestions.data.length > 0 && (
        <ul className={s.suggestions}>
          {suggestions.data.map((sug) => (
            <li key={sug.tvdb_id}>
              <button
                type="button"
                className={s.linkButton}
                onClick={() => setTvdb(String(sug.tvdb_id))}
              >
                {sug.title}
                {sug.year ? ` (${sug.year})` : ""}
              </button>
              <span className={ui.hint}>
                TVDB {sug.tvdb_id} · {plural(sug.seasons, "season")}
                {sug.in_library && " · in Sonarr"}
              </span>
            </li>
          ))}
        </ul>
      )}
      <div className={s.mapFields}>
        <Field label="TVDB id">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              value={tvdb}
              onChange={(e) => setTvdb(e.target.value.replace(/\D/g, "").slice(0, 10))}
            />
          )}
        </Field>
        <Field label="Season" hint="Leave empty if TVDB has no season for it yet.">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              value={season}
              onChange={(e) => setSeason(e.target.value.replace(/\D/g, "").slice(0, 4))}
            />
          )}
        </Field>
      </div>
      <Button
        variant="primary"
        size="sm"
        disabled={!valid}
        busy={action.isPending}
        onClick={() =>
          action.mutate({
            action: "map",
            ids: [detail.anilist_id],
            tvdb_id: tvdbId,
            tvdb_season: seasonNo,
          })
        }
      >
        Use this mapping
      </Button>
      {action.isSuccess && (
        <span className={ui.hint} role="status">
          Saved. The show is re-planned in a moment.
        </span>
      )}
      <ErrorText error={action.error} />
    </div>
  );
}

/** A film's TMDB pick: from Radarr's title lookup, or typed in. */
function MovieMapPicker({ detail }: { detail: CandidateDetail }) {
  const instances = useInstances();
  const radarrs = (instances.data ?? []).filter((i) => i.kind === "radarr");
  const [instanceId, setInstanceId] = useState<number>(detail.decision?.instance_id ?? 0);
  const chosen = instanceId || radarrs[0]?.id || 0;
  const [asked, setAsked] = useState(false);
  const suggestions = useMovieSuggestions(detail.anilist_id, chosen, asked);
  const [tmdb, setTmdb] = useState("");
  const action = useDiscoveryAction();
  const tmdbId = Number(tmdb);
  const valid = Number.isInteger(tmdbId) && tmdbId > 0 && tmdbId <= ID_MAX;

  return (
    <div className={s.mapPicker}>
      {instances.isError && !instances.data && (
        <ErrorState stale error={instances.error} onRetry={() => void instances.refetch()} />
      )}
      {radarrs.length > 1 && (
        <Field label="Look up in">
          {(p) => (
            <Select {...p} value={chosen} onChange={(e) => setInstanceId(Number(e.target.value))}>
              {radarrs.map((i) => (
                <option key={i.id} value={i.id}>
                  {i.name}
                </option>
              ))}
            </Select>
          )}
        </Field>
      )}
      <Button
        size="sm"
        disabled={!chosen}
        busy={suggestions.isFetching}
        onClick={() => (asked ? void suggestions.refetch() : setAsked(true))}
      >
        Find on TMDB by title
      </Button>
      {instances.isSuccess && radarrs.length === 0 && (
        <span className={ui.hint}>Add a Radarr instance to look movies up by title.</span>
      )}
      {suggestions.isError && <ErrorText error={suggestions.error} />}
      {suggestions.data && suggestions.data.length === 0 && (
        <span className={ui.hint}>Radarr found nothing for this title.</span>
      )}
      {suggestions.data && suggestions.data.length > 0 && (
        <ul className={s.suggestions}>
          {suggestions.data.map((sug) => (
            <li key={sug.tmdb_id}>
              <button
                type="button"
                className={s.linkButton}
                onClick={() => setTmdb(String(sug.tmdb_id))}
              >
                {sug.title}
                {sug.year ? ` (${sug.year})` : ""}
              </button>
              <span className={ui.hint}>
                TMDB {sug.tmdb_id}
                {sug.in_library && " · in Radarr"}
              </span>
            </li>
          ))}
        </ul>
      )}
      <div className={s.mapFields}>
        <Field label="TMDB movie id">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              value={tmdb}
              onChange={(e) => setTmdb(e.target.value.replace(/\D/g, "").slice(0, 10))}
            />
          )}
        </Field>
      </div>
      <Button
        variant="primary"
        size="sm"
        disabled={!valid}
        busy={action.isPending}
        onClick={() => action.mutate({ action: "map", ids: [detail.anilist_id], tmdb_id: tmdbId })}
      >
        Use this mapping
      </Button>
      {action.isSuccess && (
        <span className={ui.hint} role="status">
          Saved. The movie is re-planned in a moment.
        </span>
      )}
      <ErrorText error={action.error} />
    </div>
  );
}

function Body({ detail }: { detail: CandidateDetail }) {
  const d = detail.decision;
  const action = useDiscoveryAction();
  const act = (kind: "approve" | "reject" | "reset") =>
    action.mutate({ action: kind, ids: [detail.anilist_id] });
  const m = detail.mapping;
  const movie = detail.format === "MOVIE";
  const mapped = movie ? m?.tmdb_id : m?.tvdb_id;
  // Once it is being added or is in the *arr, a new mapping changes nothing there (the server
  // refuses it): Reset comes first.
  const inArr = ["adding", "added", "season_monitored"].includes(d?.state ?? "");
  const needsPick = !inArr && (!m || mapped == null || m.confidence !== "confirmed");
  // The *arr approving writes to: the plan's, or for a film without a plan Radarr.
  const arr = d?.plan ? planArr(d.plan) : movie ? "Radarr" : "Sonarr";

  return (
    <div className={s.drawerBody}>
      <div className={s.drawerTop}>
        <Cover id={detail.anilist_id} has={detail.has_cover} title={detail.title} />
        <div className={s.facts}>
          {detail.titles.native && (
            <span lang={detail.country ? NATIVE_LANG[detail.country] : undefined}>
              {detail.titles.native}
            </span>
          )}
          <span>
            {formatPartialDate(detail.start)} · {FORMAT_LABEL[detail.format] ?? detail.format}
            {detail.episodes ? ` · ${plural(detail.episodes, "episode")}` : ""}
          </span>
          {detail.studios.length > 0 && <span>{detail.studios.join(", ")}</span>}
          {detail.genres.length > 0 && <span>{detail.genres.join(", ")}</span>}
          {detail.language && <span>{detail.language}</span>}
          {detail.source === "anilist" && (
            <span>{formatCount(detail.popularity)} AniList users</span>
          )}
          {detail.site_url && (
            <a href={detail.site_url} target="_blank" rel="noopener noreferrer">
              Open on {SITE_NAME[detail.source]} ↗
            </a>
          )}
          {detail.mal_id != null && (
            <a
              href={`https://myanimelist.net/anime/${detail.mal_id}`}
              target="_blank"
              rel="noopener noreferrer"
            >
              Open on MyAnimeList ↗
            </a>
          )}
        </div>
      </div>

      <Section title="Decision">
        {d ? (
          <>
            <p>
              <Chip tone={STATE_TONE[d.state]}>{STATE_LABEL[d.state]}</Chip> {reasonText(d.reason)}
            </p>
            {d.plan && <p>Plan: {planText(d.plan)}</p>}
            {d.retry_at && (
              <p className={ui.hint}>
                {arr} could not take it yet. Next try <RelTime at={d.retry_at} upcoming />.
              </p>
            )}
            {d.state === "approved" && !d.retry_at && (
              <p className={ui.hint}>
                Waiting to be added to {arr}, within the daily cap of changes.
              </p>
            )}
            {d.warnings.map((w) => (
              <Alert key={w} tone="warn">
                {WARNING_TEXT[w] ?? w}
              </Alert>
            ))}
            <p className={ui.hint}>
              Updated <RelTime at={d.updated_at} />
            </p>
          </>
        ) : (
          <p className={ui.hint}>Not decided yet.</p>
        )}
        <div className={s.drawerActions}>
          {(d?.state === "proposed" || d?.state === "failed") && d.plan && (
            <Button variant="primary" busy={action.isPending} onClick={() => act("approve")}>
              {d.state === "failed" ? "Retry" : `Add to ${arr}`}
            </Button>
          )}
          {/* An approved show can wait days behind the daily cap; rejecting it cancels that. */}
          {d && !["rejected", "adding", "added", "season_monitored"].includes(d.state) && (
            <Button disabled={action.isPending} onClick={() => act("reject")}>
              {d.state === "approved" ? "Cancel approval" : "Reject"}
            </Button>
          )}
          {d && !["adding", "approved", "pending"].includes(d.state) && (
            <Button variant="ghost" disabled={action.isPending} onClick={() => act("reset")}>
              Reset
            </Button>
          )}
        </div>
        {d && !["adding", "approved", "pending"].includes(d.state) && (
          <p className={ui.hint}>
            Reset forgets what was decided and checks it against your rules again.
          </p>
        )}
        <ErrorText error={action.error} />
      </Section>

      <Section title="Rules">
        {detail.trace.length === 0 ? (
          <p className={ui.hint}>No rule has looked at this title yet.</p>
        ) : (
          <ul className={s.trace}>
            {detail.trace.map((t) => (
              <li key={t.rule_id}>
                <strong>{t.rule}</strong>:{" "}
                {t.result === "match" ? "✓ matches" : `✕ ${reasonText(t.result)}`}
              </li>
            ))}
          </ul>
        )}
      </Section>

      <Section title={movie ? "TMDB mapping" : "TVDB mapping"}>
        <p>
          {mappingText(m)}
          {/* A conflict or no mapping says so already; a mapping says where it came from. */}
          {m &&
            mapped != null &&
            ` · ${label(VIA_LABEL, m.via)} · ${label(CONFIDENCE_LABEL, m.confidence)}`}
        </p>
        <p className={ui.hint}>ID lists that link AniList to TVDB and TMDB:</p>
        {movie && (
          <ul className={s.trace}>
            {MOVIE_SOURCE_NAMES.map(([key, name]) => {
              const id = detail.evidence.movie?.[key];
              return (
                <li key={key}>
                  {name}: {id != null ? `TMDB ${id}` : NO_VALUE}
                </li>
              );
            })}
          </ul>
        )}
        {movie && <p className={ui.hint}>Its franchise on TVDB, for sequel rules:</p>}
        <ul className={s.trace}>
          {SOURCE_NAMES.map(([key, name]) => {
            const a = detail.evidence[key] as
              | { tvdb_id: number; season?: number | null }
              | null
              | undefined;
            return (
              <li key={key}>
                {name}:{" "}
                {a ? `TVDB ${a.tvdb_id}${a.season != null ? ` · S${a.season}` : ""}` : NO_VALUE}
              </li>
            );
          })}
          {detail.evidence.prequel && (
            <li>
              Prequel AniList {detail.evidence.prequel.anilist_id}: TVDB{" "}
              {detail.evidence.prequel.tvdb_id}
            </li>
          )}
        </ul>
        {needsPick && (movie ? <MovieMapPicker detail={detail} /> : <MapPicker detail={detail} />)}
      </Section>
    </div>
  );
}

/** The candidate detail as a side sheet. */
export function CandidateDrawer({ id, onClose }: { id: number | null; onClose: () => void }) {
  const detail = useCandidate(id);
  const titleId = useId();
  if (id === null) return null;
  return (
    <Dialog onClose={onClose} className={ui.sheet} aria-labelledby={titleId}>
      <div className={s.drawerHead}>
        <h2 id={titleId} className={s.drawerTitle}>
          {detail.data?.title ?? "Title"}
        </h2>
        <Button variant="ghost" icon aria-label="Close details" onClick={onClose}>
          ✕
        </Button>
      </div>
      {detail.isPending && (
        <Skeletons className={s.drawerBody} label="Loading the title…">
          <Skeleton height="10rem" />
          <Skeleton height="6rem" />
        </Skeletons>
      )}
      {detail.isError && (
        <ErrorState
          stale={!!detail.data}
          error={detail.error}
          onRetry={() => void detail.refetch()}
        />
      )}
      {detail.data && <Body detail={detail.data} />}
    </Dialog>
  );
}
