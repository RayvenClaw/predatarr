import { PropersFix } from "../instances/PropersFix";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { keys, languageName, useLanguages, type ItemDetail } from "../../api/queries";
import { StatusChips } from "../../components/StatusChips";
import {
  Alert,
  Button,
  Chip,
  cx,
  Dialog,
  ErrorState,
  ErrorText,
  Lang,
  RelTime,
  Skeleton,
  Skeletons,
  ui,
} from "../../components/ui";
import {
  BLOCKED_LABEL,
  HUNT_NOTE_LABEL,
  KIND_LABEL,
  formatBytes,
  formatDateTime,
  formatDuration,
  formatShare,
  isForever,
  itemTitle,
  label,
  plural,
  WARNING_LABEL,
  NO_VALUE,
} from "../../lib/format";
import { useLiveStatus } from "../../lib/events";
import { skippedText, useItemAction, type ItemActionName } from "./actions";
import { HuntTimeline } from "./HuntTimeline";
import { AudioLanguageDialog } from "../../components/AudioLanguage";
import { OriginalLanguage } from "../../components/OriginalLanguage";
import { HuntStateChip } from "../../components/HuntChips";
import { IgnoreDialog } from "./IgnoreDialog";
import { ReleaseCheck } from "./ReleaseCheck";
import { WaiverPanel } from "./WaiverPanel";
import { SeriesIgnore } from "./SeriesIgnore";
import { EMPTY_FILTERS, writeFilters } from "./filters";
import s from "./Findings.module.css";
import { APPS, capital, hasSeasons, isWorks } from "../../lib/apps";
import { useAppKind } from "../../api/queries";

type Tri = Schemas["Tri"];

const TRI: Record<Tri, [string, string, "ok" | "danger" | "neutral"]> = {
  pass: ["✓", "Pass", "ok"],
  fail: ["✕", "Fail", "danger"],
  unknown: ["?", "Can't tell", "neutral"],
};

/** Why an item is skipped (`Trace.excluded`), to end "Skipped because:". */
const SKIP_REASON: Record<string, string> = {
  tag: "a tag excludes it",
  unmonitored: "it is unmonitored in the *arr",
  unreleased: "it is not released yet",
  no_target: "its instance has no target for it",
};

/** What a rule asked for (`deu`, `$original` or `$original=eng`), in words. */
function wantedLanguage(langs: Schemas["LanguageOut"][] | undefined, want: string) {
  const [code = want, original] = want.split("=");
  if (code !== "$original" || !original) return languageName(langs, code);
  return `${languageName(langs, code)} (${languageName(langs, original)})`;
}

function TriBadge({ value }: { value: Tri | null | undefined }) {
  if (!value) return <span className={s.none}>—</span>;
  const [icon, text, tone] = TRI[value];
  return (
    <Chip tone={tone} icon={icon}>
      {text}
    </Chip>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className={s.section}>
      <h3 className={ui.eyebrow}>{title}</h3>
      {children}
    </section>
  );
}

function Poster({ id, has, title }: { id: number; has: boolean; title: string }) {
  const [failed, setFailed] = useState(false);
  if (!has || failed) {
    return (
      <div className={s.posterPlaceholder} role="img" aria-label={`No poster for ${title}`}>
        <span aria-hidden="true">▣</span>
      </div>
    );
  }
  return (
    <img
      className={s.poster}
      // Relative to <base href>; the server proxies the *arr image (404/502 → placeholder).
      src={`api/v1/items/${id}/poster`}
      alt={`Poster for ${title}`}
      // In view as soon as the drawer opens: lazy would only wait for layout. Decoded off the
      // main thread, so the drawer's opening does not wait for it.
      decoding="async"
      onError={() => setFailed(true)}
    />
  );
}

/** A release group the proxy leaves out for the title after the loop, and the way to let it through. */
function BlockedGroup({ block, itemId }: { block: Schemas["BlockedGroup"]; itemId: number }) {
  const qc = useQueryClient();
  const lift = useMutation({
    mutationFn: () =>
      unwrap(api.DELETE("/api/v1/group-blocks/{id}", { params: { path: { id: block.id } } })),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.item(itemId) });
      void qc.invalidateQueries({ queryKey: ["group-blocks"] });
    },
  });
  return (
    <li className={cx(ui.row, s.blockedGroup)}>
      <span>
        Releases of the group <strong>{block.release_group}</strong> are left out for this title
        until {formatDateTime(block.expires_at)}.
      </span>
      <Button size="sm" busy={lift.isPending} onClick={() => lift.mutate()}>
        Allow again
      </Button>
      <ErrorText error={lift.error} />
    </li>
  );
}

/**
 * Imports of the hunt's grabs that left the item still violating its target, and whether they
 * took it out of the hunt as an upgrade loop.
 */
function UpgradeLoop({
  loop,
  itemId,
  langs,
}: {
  loop: Schemas["UpgradeLoop"];
  itemId: number;
  langs: Schemas["LanguageOut"][] | undefined;
}) {
  return (
    <>
      {loop.looped_at ? (
        <Alert tone="warn" icon="↻">
          <strong>
            No longer searched since {formatDateTime(loop.looped_at)}.{" "}
            {loop.retry_at
              ? `Searched again from ${formatDateTime(loop.retry_at)}.`
              : "Searched again only after Reset or Hunt now."}
          </strong>
          <span>{loop.summary}</span>
        </Alert>
      ) : (
        <p>
          {loop.summary}
          {loop.threshold > 0 && (
            <span className={ui.muted}>
              {" "}
              After {plural(loop.threshold, "such import")} the item is no longer searched for a
              while.
            </span>
          )}
        </p>
      )}
      {loop.advice && <p>{loop.advice}</p>}
      {loop.blocked.length > 0 && (
        <ul className={s.tracks} aria-label="Groups left out">
          {loop.blocked.map((b) => (
            <BlockedGroup key={b.id} block={b} itemId={itemId} />
          ))}
        </ul>
      )}
      <ul className={s.tracks} aria-label="Imports without a fix">
        {loop.grabs.map((g) => (
          <li key={`${g.imported_at}-${g.grabbed_at}-${g.release ?? ""}`}>
            <code className={cx(s.raw, s.break)}>{g.release ?? "(release name unknown)"}</code>
            <span className={ui.muted}>
              {" · "}
              {g.release_group ? `group ${g.release_group}, ` : ""}via {g.indexer}, imported{" "}
              <RelTime at={g.imported_at} />
              {g.kinds.length > 0 &&
                ` · still lacked ${g.kinds.map((k) => label(KIND_LABEL, k).toLowerCase()).join(", ")}`}
              {g.audio &&
                ` · audio: ${g.audio.length > 0 ? g.audio.map((c) => languageName(langs, c)).join(", ") : "none tagged"}`}
            </span>
          </li>
        ))}
      </ul>
    </>
  );
}

function TrackList({
  tracks,
  langs,
  empty,
}: {
  tracks: Schemas["Track"][] | null | undefined;
  langs: Schemas["LanguageOut"][] | undefined;
  empty: string;
}) {
  if (!tracks) return <p className={ui.muted}>{empty}</p>;
  if (tracks.length === 0) return <p className={ui.muted}>None.</p>;
  return (
    <ul className={s.tracks}>
      {tracks.map((t, i) => (
        <li key={`${t.raw}-${i}`}>
          <code className={s.raw}>{t.raw || "(empty)"}</code>
          <span aria-hidden="true"> → </span>
          <span className="visually-hidden"> means </span>
          {t.lang ? (
            <>
              <Lang code={t.lang} /> {languageName(langs, t.lang)}
            </>
          ) : (
            <span className={ui.muted}>undetermined</span>
          )}
        </li>
      ))}
    </ul>
  );
}

function Trace({
  detail,
  langs,
}: {
  detail: ItemDetail;
  langs: Schemas["LanguageOut"][] | undefined;
}) {
  const { trace } = detail;
  return (
    <div className={s.trace}>
      {trace.excluded && (
        <p>
          Skipped because: <strong>{label(SKIP_REASON, trace.excluded)}</strong>
        </p>
      )}
      {trace.media_info_missing && (
        <Alert tone="info" icon="i">
          <span>{WARNING_LABEL.media_info_missing}</span>
        </Alert>
      )}
      {trace.subtitles_unclear && (
        <Alert tone="info" icon="i">
          <span>{WARNING_LABEL.subtitles_unclear}</span>
        </Alert>
      )}
      <p className={s.traceLine}>
        Languages overall: <TriBadge value={trace.accept} />
      </p>
      {trace.preferred && trace.upgrade_until && (
        <p className={s.traceLine}>
          Hunting until{" "}
          {trace.upgrade_until === 1
            ? "alternative 1"
            : `one of alternatives 1–${trace.upgrade_until}`}{" "}
          passes: <TriBadge value={trace.preferred} />
        </p>
      )}
      {(trace.alternatives ?? []).length > 0 && (
        <ol className={s.alts}>
          {(trace.alternatives ?? []).map((alt, i) => (
            <li key={i} className={s.altTrace}>
              <span className={s.altName}>
                Alternative {i + 1}: <TriBadge value={alt.result} />
              </span>
              <ul className={s.clauses}>
                {alt.clauses.map((c, j) => (
                  <li key={j}>
                    <span className={s.clauseName}>
                      {c.clause === "subtitles" ? "Subtitles" : "Audio"}{" "}
                      <span className={ui.muted}>
                        ({c.mode === "all_of" ? "all of" : "any of"})
                      </span>
                    </span>{" "}
                    <TriBadge value={c.result} />
                    <ul className={s.langTrace}>
                      {c.langs.map((l, k) => (
                        <li key={k}>
                          {wantedLanguage(langs, l.want)} <TriBadge value={l.result} />
                          {l.via && <span className={ui.muted}> ({l.via})</span>}
                        </li>
                      ))}
                    </ul>
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ol>
      )}
      {trace.quality && (
        <p className={s.traceLine}>
          Quality: <TriBadge value={trace.quality.result} />{" "}
          <span className={ui.muted}>
            {trace.quality.resolution ? `${trace.quality.resolution}p` : "resolution unknown"}
            {trace.quality.min_resolution ? ` (minimum ${trace.quality.min_resolution}p)` : ""}
            {trace.quality.use_arr_cutoff &&
              (trace.quality.cutoff_not_met ? " · cutoff not met" : " · cutoff met")}
          </span>
        </p>
      )}
    </div>
  );
}

function Body({ detail }: { detail: ItemDetail }) {
  const languages = useLanguages();
  const langs = languages.data;
  const { item, file, hunt } = detail;
  const kind = useAppKind(item.instance_id);
  const app = APPS[kind ?? (item.media === "movie" ? "radarr" : "sonarr")];
  const title = itemTitle(item);
  const action = useItemAction();
  const [ignoring, setIgnoring] = useState(false);
  const [note, setNote] = useState("");
  const [running, setRunning] = useState<ItemActionName | null>(null);
  const ignored = item.status === "ignored";
  const run = (name: ItemActionName, done: string) => {
    setRunning(name);
    setNote("");
    action.mutate(
      { action: name, ids: [item.id] },
      { onSuccess: (affected) => setNote(affected > 0 ? done : skippedText(name, 1)) },
    );
  };

  return (
    <div className={s.drawerBody}>
      <div className={s.drawerHero}>
        <Poster id={item.id} has={item.has_poster} title={title} />
        <div className={s.heroText}>
          <p className={ui.muted}>
            <Link to={`/instances/${item.instance_id}`}>{item.instance_name}</Link> ·{" "}
            {capital(app.item)}
          </p>
          <span className={s.chips}>
            <StatusChips
              status={item.status}
              kinds={item.kinds}
              blocked={item.blocked_reason}
              inferred={item.inferred}
              waived={item.waived}
            />
          </span>
          <p>
            Target:{" "}
            <strong>
              {detail.target ? (
                <Link to={`/targets/${detail.target.id}`}>{detail.target.name}</Link>
              ) : (
                "none"
              )}
            </strong>
          </p>
          <p>
            Original language:{" "}
            <strong>
              {detail.original_language.code
                ? `${detail.original_language.name ?? languageName(langs, detail.original_language.code)}`
                : "undetermined"}
            </strong>
            {detail.original_language.code && (
              <>
                {" "}
                <Lang code={detail.original_language.code} />
              </>
            )}
            {detail.original_language.raw && (
              <span className={ui.muted}> (reported: {detail.original_language.raw})</span>
            )}
          </p>
          {!isWorks(kind) && (
            <OriginalLanguage
              target={{ item: item.id }}
              override={detail.original_override}
              series={item.media === "episode"}
            />
          )}
          {detail.audio_language?.untagged && <UntaggedAudio detail={detail} />}
          {/* One wrapping row for the item's buttons and the series' own, which sat alone on a second. */}
          <div className={s.drawerActions}>
            <div className={ui.actions}>
              <Button
                size="sm"
                variant="primary"
                busy={action.isPending && running === "hunt"}
                disabled={ignored || action.isPending}
                title={
                  ignored ? "Unignore it first." : "Manual hunts still obey the search limits."
                }
                onClick={() => run("hunt", "Hunt queued. It still obeys the search limits.")}
              >
                Hunt now
              </Button>
              <Button
                size="sm"
                busy={action.isPending && running === "rescan"}
                disabled={action.isPending}
                onClick={() => run("rescan", "Rescan requested.")}
              >
                Rescan
              </Button>
              <Button
                size="sm"
                busy={action.isPending && running === "reset"}
                disabled={action.isPending}
                title="Clears attempts, cooldown, Given up and an upgrade loop."
                onClick={() => run("reset", "Item reset.")}
              >
                Reset
              </Button>
              {ignored ? (
                <Button
                  size="sm"
                  busy={action.isPending && running === "unignore"}
                  disabled={action.isPending}
                  onClick={() => run("unignore", "Item unignored.")}
                >
                  Unignore
                </Button>
              ) : (
                // Busy once the browser closed its dialog while the ignore runs.
                <Button
                  size="sm"
                  busy={action.isPending && running === "ignore" && !ignoring}
                  disabled={action.isPending}
                  onClick={() => setIgnoring(true)}
                >
                  Ignore…
                </Button>
              )}
            </div>
            {item.media === "episode" && item.series_arr_id != null && (
              <SeriesIgnore item={item} detail={detail} />
            )}
          </div>
          {item.media === "episode" && item.series_arr_id != null && (
            <>
              {/* A way to another view, not an action on this item: a link, so the buttons above
                  stay the only buttons. */}
              <span className={ui.hint}>
                <Link
                  to={`/findings?${writeFilters({
                    ...EMPTY_FILTERS,
                    instance: item.instance_id,
                    series: item.series_arr_id,
                  }).toString()}`}
                >
                  All {app.items} of this {app.title}
                </Link>
              </span>
            </>
          )}
          <span className={ui.hint} role="status">
            {note}
          </span>
          {!ignoring && <ErrorText error={action.error} />}
        </div>
      </div>

      {(item.blocked_reason || detail.fix || detail.warnings.length > 0) && (
        <Section title="Can it be fixed?">
          {item.blocked_reason && (
            <Alert tone="warn" icon="!">
              <strong>Blocked: {label(BLOCKED_LABEL, item.blocked_reason)}</strong>
              {detail.fix && <span>{detail.fix}</span>}
            </Alert>
          )}
          {!item.blocked_reason && detail.fix && <p>{detail.fix}</p>}
          {detail.warnings.map((w) => (
            <Alert key={w} tone="info" icon="i">
              <span>{WARNING_LABEL[w] ?? label(BLOCKED_LABEL, w)}</span>
              {w === "file_revision" && (
                <PropersFix instanceId={item.instance_id} name={item.instance_name} />
              )}
            </Alert>
          ))}
        </Section>
      )}

      {detail.upgrade_loop && (
        <Section title="Imports without a fix">
          <UpgradeLoop loop={detail.upgrade_loop} itemId={detail.item.id} langs={langs} />
        </Section>
      )}

      {item.kinds.length > 0 && (
        <Section title="Is a fix out there?">
          <ReleaseCheck
            itemId={item.id}
            check={detail.release_check}
            arr={app.name}
            episode={kind ? hasSeasons(kind) : item.media === "episode"}
          />
        </Section>
      )}

      <Section title="Why this status">
        <Trace detail={detail} langs={langs} />
      </Section>

      <Section title="File">
        {file ? (
          <dl className={s.facts}>
            <dt>Path</dt>
            <dd className={s.break}>{file.relative_path}</dd>
            <dt>Release</dt>
            <dd className={s.break}>{file.release_name ?? NO_VALUE}</dd>
            <dt>Size</dt>
            <dd>{formatBytes(file.size)}</dd>
            <dt>Quality</dt>
            <dd>
              {file.quality.name}
              {file.quality.resolution > 0 && ` · ${file.quality.resolution}p`}
              {file.quality.source && ` · ${file.quality.source}`}
            </dd>
            <dt>Custom format score</dt>
            <dd>
              {file.cf_score}
              {file.cutoff_not_met && (
                <>
                  {" "}
                  <Chip tone="warn" icon="◇">
                    Cutoff not met
                  </Chip>
                </>
              )}
            </dd>
          </dl>
        ) : (
          <p className={ui.muted}>No file on disk.</p>
        )}
      </Section>

      {file && (
        <>
          <Section title="Audio tracks">
            <TrackList tracks={file.audio} langs={langs} empty="No media info for this file." />
            {file.release_langs.length > 0 && (
              <p className={ui.hint}>
                Release name says:{" "}
                {file.release_langs
                  .map((t) => (t.lang ? languageName(langs, t.lang) : t.raw))
                  .join(", ")}
                {item.inferred && " (used because the audio tags are undetermined)"}
              </p>
            )}
          </Section>
          <Section title="Subtitles">
            <h4 className={s.subhead}>Embedded</h4>
            <TrackList
              tracks={file.embedded_subs}
              langs={langs}
              empty="No media info for this file."
            />
            <h4 className={s.subhead}>External files</h4>
            {!file.external_subs ? (
              <p className={ui.muted}>Not fetched yet.</p>
            ) : file.external_subs.length === 0 ? (
              <p className={ui.muted}>None.</p>
            ) : (
              <ul className={s.tracks}>
                {file.external_subs.map((x) => (
                  <li key={x.path}>
                    <code className={s.break}>{x.path}</code> →{" "}
                    {x.lang ? (
                      <>
                        <Lang code={x.lang} /> {languageName(langs, x.lang)}
                      </>
                    ) : (
                      <span className={ui.muted}>undetermined</span>
                    )}
                    {x.forced && (
                      <>
                        {" "}
                        <Chip tone="outline">Forced</Chip>
                      </>
                    )}
                    {x.sdh && (
                      <>
                        {" "}
                        <Chip tone="outline">SDH</Chip>
                      </>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </Section>
        </>
      )}

      <Section title="Leave it alone">
        <WaiverPanel key={`${detail.item.id}-${detail.waiver?.updated_at ?? 0}`} detail={detail} />
      </Section>

      <Section title="Hunt">
        <dl className={s.facts}>
          <dt>State</dt>
          <dd>
            <HuntStateChip state={hunt.state} cooldownUntil={hunt.cooldown_until} />
          </dd>
          <dt>Attempts</dt>
          <dd>{hunt.attempts}</dd>
          <dt>Last searched</dt>
          <dd>
            <RelTime at={hunt.last_searched_at} />
          </dd>
          {hunt.chance && (
            <>
              <dt>Chance</dt>
              <dd>
                {hunt.chance.long_shot ? "Long shot" : "Likely enough"}: about{" "}
                {formatShare(hunt.chance.per_search, 1)} of searches for titles like this bring a
                fix, on average {formatShare(hunt.chance.average, 1)}
              </dd>
            </>
          )}
          {hunt.release && (
            <>
              <dt>Just out</dt>
              <dd>
                Since {formatDateTime(hunt.release.released_at)}. Searched from{" "}
                {formatDateTime(hunt.release.search_at)}
                {hunt.release.retry_until > hunt.release.search_at &&
                  `, then every ${formatDuration(hunt.release.retry_secs)} until ${formatDateTime(hunt.release.retry_until)}`}
              </dd>
            </>
          )}
          {hunt.empty_searches > 0 && (
            <>
              <dt>Found nothing</dt>
              <dd>
                {plural(hunt.empty_searches, "search", "searches")} in a row, next wait{" "}
                {formatDuration(hunt.next_wait_secs)}
              </dd>
            </>
          )}
          {hunt.note && (
            <>
              <dt>Last attempt</dt>
              <dd>{label(HUNT_NOTE_LABEL, hunt.note)}</dd>
            </>
          )}
          {hunt.cooldown_until && (
            <>
              <dt>Cooldown until</dt>
              <dd>{formatDateTime(hunt.cooldown_until)}</dd>
            </>
          )}
          {ignored && (
            <>
              <dt>Ignored until</dt>
              <dd>
                {hunt.ignored_until && !isForever(hunt.ignored_until)
                  ? formatDateTime(hunt.ignored_until)
                  : "forever"}
              </dd>
              {hunt.ignore_reason && (
                <>
                  <dt>Reason</dt>
                  <dd className={s.break}>{hunt.ignore_reason}</dd>
                </>
              )}
            </>
          )}
        </dl>
        <h4 className={s.subhead}>Timeline</h4>
        <HuntTimeline itemId={item.id} />
      </Section>

      <Section title="Tags">
        {detail.tags.length ? (
          <span className={s.chips}>
            {detail.tags.map((t) => (
              <Chip key={t} tone="outline" wrap>
                {t}
              </Chip>
            ))}
          </span>
        ) : (
          <p className={ui.muted}>No tags.</p>
        )}
      </Section>

      <IgnoreDialog
        key={String(ignoring)}
        count={1}
        open={ignoring}
        onOpenChange={(o) => {
          setIgnoring(o);
          // As in the bulk bar: not a running ignore's, which would lose its own outcome.
          if (!o && !action.isPending) action.reset();
        }}
        busy={action.isPending}
        error={action.error}
        onConfirm={(options) => {
          setRunning("ignore");
          setNote("");
          action.mutate(
            { action: "ignore", ids: [item.id], options },
            {
              onSuccess: () => {
                setIgnoring(false);
                setNote("Item ignored.");
              },
            },
          );
        }}
      />
    </div>
  );
}

/** The item detail as a side sheet; open state lives in `?item=<id>`. */
/** Its audio names no language: say which it is, for the movie, the series or the season. */
function UntaggedAudio({ detail }: { detail: ItemDetail }) {
  const langs = useLanguages();
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const { item, audio_language: set } = detail;
  const code = set.season ?? set.title;
  return (
    <span className={ui.inlineWrap}>
      <span className={ui.muted}>
        {code
          ? `Audio without a language counts as ${languageName(langs.data, code)}, ${set.season ? "for this season" : item.media === "movie" ? "for this movie" : "for the whole series"}.`
          : "The file does not say which language its audio is."}
      </span>
      <span className={ui.ghostRow}>
        <Button size="sm" variant="ghost" onClick={() => setOpen(true)}>
          {code ? "Change" : "Say which it is"}
        </Button>
      </span>
      <span className={ui.hint} role="status">
        {note}
      </span>
      {open && (
        <AudioLanguageDialog
          item={item.id}
          title={item.title}
          season={item.media === "episode" ? (item.season ?? undefined) : undefined}
          current={set}
          onClose={(done) => {
            setOpen(false);
            setNote(done ?? "");
          }}
        />
      )}
    </span>
  );
}

export function ItemDrawer({ id, onClose }: { id: number | null; onClose: () => void }) {
  const live = useLiveStatus() === "open";
  const detail = useQuery({
    queryKey: keys.item(id ?? 0),
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/items/{id}", { params: { path: { id: id ?? 0 } }, signal })),
    enabled: id !== null,
    // A release check runs in the background; follow it until it ends. With the live stream
    // open its end arrives as an event (item.updated), so polling is only a slow safety net.
    refetchInterval: (q) => (q.state.data?.release_check.running ? (live ? 15_000 : 2_000) : false),
  });
  const title = detail.data ? itemTitle(detail.data.item) : "Item";
  const titleId = useId();

  if (id === null) return null;
  return (
    <Dialog onClose={onClose} className={ui.sheet} aria-labelledby={titleId}>
      <div className={s.drawerHead}>
        <h2 id={titleId} className={s.drawerTitle}>
          {title}
        </h2>
        <Button variant="ghost" icon aria-label="Close details" onClick={onClose}>
          ✕
        </Button>
      </div>
      {detail.isPending && (
        <Skeletons className={s.drawerBody} label="Loading details…">
          <Skeleton height="10rem" />
          <Skeleton height="6rem" />
          <Skeleton height="6rem" />
        </Skeletons>
      )}
      {detail.isError && (
        <ErrorState
          stale={!!detail.data}
          title="Could not load this item"
          error={detail.error}
          onRetry={() => void detail.refetch()}
        />
      )}
      {/* Keyed: a note or error about one item must not show on the next. */}
      {detail.data && <Body key={detail.data.item.id} detail={detail.data} />}
    </Dialog>
  );
}
