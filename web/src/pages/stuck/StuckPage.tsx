/** `/stuck`: why findings stay open, by cause, and one action per title (SPEC §7.12.1). */
import {
  keepPreviousData,
  useInfiniteQuery,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { AudioLanguageDialog } from "../../components/AudioLanguage";
import { InstanceSelect } from "../../components/InstanceSelect";
import { LoadMore } from "../../components/LoadMore";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  buttonClass,
  Card,
  Chip,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
  RelTime,
  Table,
  ui,
} from "../../components/ui";
import { liveStaleTime } from "../../lib/events";
import { formatCount, plural } from "../../lib/format";
import { oneLine, refreshItemViews, useItemAction } from "../findings/actions";
import { GroupHuntButton } from "../findings/GroupHunt";
import { IgnoreDialog } from "../findings/IgnoreDialog";
import { causeOf } from "./causes";
import s from "./Stuck.module.css";
import { useAppKind } from "../../api/queries";
import { appOf } from "../../lib/apps";

type Title = Schemas["StuckTitle"];
type Cause = Schemas["StuckCause"];

const Q_MAX = 200;

function readFilters(p: URLSearchParams) {
  const instance = Number(p.get("instance"));
  return {
    instance: Number.isSafeInteger(instance) && instance > 0 ? instance : null,
    cause: (p.get("cause") ?? "").slice(0, 64),
    q: (p.get("q") ?? "").replace(/\p{Cc}/gu, "").slice(0, Q_MAX),
  };
}

const series = (t: Title) => t.media === "series" && t.series_arr_id != null;

function findings(t: Title) {
  const p = new URLSearchParams(
    series(t)
      ? {
          status: "violation,missing",
          instance: String(t.instance_id),
          series: String(t.series_arr_id),
        }
      : { item: String(t.item_ids[0]) },
  );
  return `/findings?${p.toString()}`;
}

/** The button for one title: what helps against its cause. */
function Action({
  title: t,
  cause,
  onNote,
}: {
  title: Title;
  cause: string;
  onNote: (note: string) => void;
}) {
  const qc = useQueryClient();
  const [open, setOpen] = useState<"language" | "ignore" | null>(null);
  const action = useItemAction();
  const first = t.item_ids[0] ?? 0;
  const kind = useAppKind(t.instance_id);
  const ignoreSeries = useMutation({
    mutationFn: (o: { reason?: string; until?: number }) =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/series/{series}/ignore", {
          params: { path: { id: t.instance_id, series: t.series_arr_id ?? 0 } },
          body: { until: o.until, reason: oneLine(o.reason ?? "") || undefined },
        }),
      ),
    onSuccess: () => refreshItemViews(qc),
  });
  // Files without a language are the likeliest reason of a loop, and one answer settles them all.
  const help =
    t.untagged > 0 && (cause === "looping" || cause === "given_up")
      ? "language"
      : causeOf(cause).help;
  const busy = action.isPending || ignoreSeries.isPending;
  switch (help) {
    case "retry":
      return (
        <>
          <Button
            size="sm"
            busy={busy}
            aria-label={`Try again: ${t.title}`}
            onClick={() =>
              action.mutate(
                { action: "reset", ids: t.item_ids },
                {
                  onSuccess: (n) =>
                    onNote(`${plural(n, "item")} of ${t.title} will be searched again.`),
                },
              )
            }
          >
            Try again
          </Button>
          <ErrorText error={action.error} />
        </>
      );
    case "language":
      return (
        <>
          <Button
            size="sm"
            aria-label={`Set the audio language of ${t.title}`}
            onClick={() => setOpen("language")}
          >
            Set the audio language…
          </Button>
          {open === "language" && (
            <AudioLanguageDialog
              item={first}
              title={t.title}
              season={series(t) && t.seasons.length === 1 ? t.seasons[0] : undefined}
              onClose={(note) => {
                setOpen(null);
                if (note) onNote(`${t.title}: ${note}`);
              }}
            />
          )}
        </>
      );
    case "ignore":
      return (
        <>
          <Button size="sm" aria-label={`Ignore ${t.title}`} onClick={() => setOpen("ignore")}>
            Ignore…
          </Button>
          {open === "ignore" && (
            <IgnoreDialog
              open
              count={t.items}
              series={series(t) ? appOf(kind) : undefined}
              busy={busy}
              error={action.error ?? ignoreSeries.error}
              onOpenChange={(o) => {
                if (o) return;
                setOpen(null);
                action.reset();
                ignoreSeries.reset();
              }}
              onConfirm={(options) => {
                const onSuccess = () => {
                  setOpen(null);
                  onNote(`${t.title} is ignored.`);
                };
                if (series(t)) ignoreSeries.mutate(options, { onSuccess });
                else action.mutate({ action: "ignore", ids: t.item_ids, options }, { onSuccess });
              }}
            />
          )}
        </>
      );
    case "hunt":
      return series(t) ? (
        <GroupHuntButton
          instanceId={t.instance_id}
          seriesArrId={t.series_arr_id ?? 0}
          season={null}
          title={t.title}
        />
      ) : (
        <>
          <Button
            size="sm"
            busy={busy}
            aria-label={`Hunt now: ${t.title}`}
            onClick={() =>
              action.mutate(
                { action: "hunt", ids: t.item_ids },
                { onSuccess: () => onNote(`Hunt queued for ${t.title}.`) },
              )
            }
          >
            Hunt now
          </Button>
          <ErrorText error={action.error} />
        </>
      );
    case "dubs":
      return (
        <Link
          className={buttonClass("secondary", "sm")}
          to={`/library?${new URLSearchParams({ q: t.title }).toString()}`}
        >
          Open in the Library
        </Link>
      );
    case "preflight":
    case "settings":
      return (
        <Link
          className={buttonClass("secondary", "sm")}
          to={`/instances/${t.instance_id}?tab=${help}`}
        >
          {help === "settings" ? "Hunt settings" : "See the fix"}
        </Link>
      );
    default:
      return null;
  }
}

function Causes({
  causes,
  chosen,
  onChoose,
}: {
  causes: Cause[];
  chosen: string;
  onChoose: (cause: string) => void;
}) {
  return (
    <div className={s.causes} role="group" aria-label="Causes">
      {causes.map((c) => (
        <button
          key={c.cause}
          type="button"
          className={cx(s.cause, c.cause === chosen && s.chosen)}
          aria-pressed={c.cause === chosen}
          onClick={() => onChoose(c.cause)}
        >
          <span className={s.causeName}>
            {causeOf(c.cause).label}
            {c.blocked && <Chip tone="warn">Blocked</Chip>}
          </span>
          <span className={s.causeCount}>{formatCount(c.items)}</span>
          <span className={ui.hint}>
            {plural(c.titles, "title")}
            {c.searches > 0 && ` · ${plural(c.searches, "search", "searches")} spent`}
          </span>
        </button>
      ))}
    </div>
  );
}

export function StuckPage() {
  const [params, setParams] = useSearchParams();
  const filters = readFilters(params);
  const [note, setNote] = useState("");
  const update = (key: string, value: string | null, replace = false) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (value) next.set(key, value);
        else next.delete(key);
        return next;
      },
      { replace },
    );
  const base = {
    ...(filters.instance !== null ? { instance: filters.instance } : {}),
    ...(filters.q.trim() ? { q: filters.q.trim() } : {}),
  };
  const q = useInfiniteQuery({
    queryKey: ["stuck", base, filters.cause],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/stuck", {
          params: {
            query: {
              ...base,
              ...(filters.cause ? { cause: filters.cause } : {}),
              offset: pageParam,
            },
          },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => last.next_offset ?? undefined,
    placeholderData: keepPreviousData,
    staleTime: liveStaleTime,
  });
  const head = q.data?.pages[0];
  const titles = q.data?.pages.flatMap((p) => p.titles) ?? [];
  const chosen = filters.cause ? causeOf(filters.cause) : null;
  return (
    <>
      <PageHeader
        title="Why stuck"
        description={
          head
            ? `${plural(head.total, "open finding")}, each under the one reason it is still open.`
            : "Why findings are still open, by reason."
        }
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SearchBox
          id="stuck-search"
          label="Search titles"
          placeholder="Search titles…"
          value={filters.q}
          onChange={(v) => update("q", v, true)}
        />
        <label className={ui.inline}>
          <span className="visually-hidden">Instance</span>
          <InstanceSelect
            value={filters.instance}
            onChange={(i) => update("instance", i === null ? null : String(i))}
          />
        </label>
      </div>
      {q.isPending && <Loading />}
      {q.isError && !q.isFetchNextPageError && (
        <ErrorState
          title="Could not load the reasons"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {head && head.causes.length === 0 && (
        <EmptyState title={filters.q ? "No open finding has this title" : "Nothing is stuck"}>
          {filters.q ? "Try another word." : "No finding is open, apart from those you ignored."}
        </EmptyState>
      )}
      {head && head.causes.length > 0 && (
        <Causes
          causes={head.causes}
          chosen={filters.cause}
          onChoose={(c) => {
            setNote("");
            update("cause", c === filters.cause ? null : c);
          }}
        />
      )}
      <p className={ui.hint} role="status">
        {note}
      </p>
      {head && head.causes.length > 0 && !chosen && (
        <p className={ui.muted}>Pick a reason to see its movies and series, and what helps.</p>
      )}
      {chosen && (
        <Card aria-labelledby="stuck-title" aria-busy={q.isPlaceholderData || undefined}>
          <h2 id="stuck-title" className={ui.cardTitle}>
            {chosen.label}
          </h2>
          <p className={ui.hint}>{chosen.text}</p>
          {q.data && !q.isPlaceholderData && titles.length === 0 && (
            <EmptyState title="Nothing is stuck for this reason" />
          )}
          {!q.isPlaceholderData && titles.length > 0 && (
            <div className={ui.tableWrap}>
              <Table aria-label={chosen.label}>
                <thead>
                  <tr>
                    <th scope="col">Title</th>
                    <th scope="col" className={ui.num}>
                      Items
                    </th>
                    <th scope="col" className={ui.num}>
                      Searches
                    </th>
                    <th scope="col">Last searched</th>
                    <th scope="col">
                      <span className="visually-hidden">What helps</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {titles.map((t) => (
                    <tr key={`${t.instance_id}-${t.series_arr_id ?? `i${t.item_ids[0]}`}`}>
                      <th scope="row">
                        <Link to={findings(t)}>
                          {t.title}
                          {t.media === "movie" && t.year ? ` (${t.year})` : ""}
                        </Link>
                        <span className={s.meta}>
                          {t.instance_name}
                          {t.seasons.length > 0 && ` · ${plural(t.seasons.length, "season")}`}
                          {t.untagged > 0 &&
                            ` · ${formatCount(t.untagged)} without an audio language`}
                        </span>
                      </th>
                      <td className={ui.num}>{formatCount(t.items)}</td>
                      <td className={ui.num}>{formatCount(t.searches)}</td>
                      <td>
                        <RelTime at={t.last_searched_at} />
                      </td>
                      <td>
                        <Action title={t} cause={filters.cause} onNote={setNote} />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </Table>
            </div>
          )}
          <LoadMore query={q} />
        </Card>
      )}
    </>
  );
}
