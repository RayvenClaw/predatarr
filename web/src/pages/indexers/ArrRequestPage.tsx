import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { Link, useParams } from "react-router";
import { api, ApiError, unwrap, type Schemas } from "../../api/client";
import {
  Card,
  Chip,
  EmptyState,
  ErrorState,
  PageHeader,
  ReleaseName,
  RelTime,
  Select,
  Skeleton,
  Skeletons,
  cx,
  ui,
  type Tone,
  Table,
} from "../../components/ui";
import { formatBytes, formatCount, formatDateTime, formatMs, NO_VALUE } from "../../lib/format";
import { ORIGIN_TEXT, ruleText } from "./queries";
import s from "./Requests.module.css";
import { describeQuery, errorText } from "./RequestsPage";

type Detail = Schemas["ArrRequestOut"];
type Release = Schemas["ReleaseOut"];

const KIND_LABEL: Record<string, string> = {
  search: "Search",
  rss: "RSS poll",
  caps: "Capabilities",
};

/** Why an indexer behind the shared entry was not asked. */
const SKIP_TEXT: Record<string, string> = {
  rss_off: "RSS is switched off for this indexer in the instance.",
  search_off: "Searches are switched off for this indexer in the instance.",
  categories: "The indexer is linked without any of the categories asked for.",
  unsupported: "The indexer offers no such search.",
  no_title:
    "The indexer cannot search by the ids sent, and the item is not in predatarr's library to search by its title.",
};

const DECISION: Record<string, [Tone, string, string]> = {
  sent: ["ok", "✓", "Sent"],
  filtered: ["warn", "✕", "Filtered out"],
  min_seeders: ["warn", "✕", "Too few seeders"],
  no_link: ["danger", "✕", "No download link"],
};

const NOTE_TEXT: Record<string, string> = {
  would_filter: "The filter is only recording; it would have removed this.",
  kept_guard:
    "The filter would remove it, but RSS always keeps a release so the feed is never empty.",
  unsure: "The filter could not decide every rule, so it kept it.",
  multi_languages: "Sent with the languages MULTi stands for on this indexer.",
  filter_failed: "The filter could not judge this page, so it was sent unjudged.",
};

const SHOWS = [
  { value: "", label: "Every release" },
  { value: "sent", label: "Sent" },
  { value: "not_sent", label: "Not sent" },
  { value: "renamed", label: "Renamed" },
] as const;
type Show = (typeof SHOWS)[number]["value"];

/** Why a release was not sent, or what to know about a sent one. */
export function why(r: Release): string {
  const rule = r.rule ? ruleText(r.rule) : null;
  const profile = r.profile_name ?? (r.profile_id !== null ? `profile #${r.profile_id}` : null);
  const by = rule ? `${rule}${profile ? ` (${profile})` : ""}` : null;
  switch (r.decision) {
    case "filtered":
      return by ?? "The release filter removed it.";
    case "min_seeders":
      return "Fewer seeders than this indexer's minimum in the instance.";
    case "no_link":
      return "predatarr could not make a download link for it.";
  }
  const parts: string[] = [];
  if (r.note) parts.push(NOTE_TEXT[r.note] ?? r.note);
  if (by && r.note !== "filter_failed") parts.push(by);
  if (r.title_ambiguous) parts.push("The title fits several library items, so it was not renamed.");
  return parts.join(" ");
}

function shown(r: Release, show: Show): boolean {
  switch (show) {
    case "sent":
      return r.decision === "sent";
    case "not_sent":
      return r.decision !== "sent";
    case "renamed":
      return r.sent_title !== null || r.would_title !== null;
    default:
      return true;
  }
}

function ReleaseRow({ r }: { r: Release }) {
  const [tone, icon, label] = DECISION[r.decision] ?? ["neutral", "?", r.decision];
  return (
    <tr>
      <td>
        <Chip tone={tone} icon={icon}>
          {label}
        </Chip>
      </td>
      <td className={s.title}>
        <ReleaseName text={r.sent_title ?? r.title} />
        {r.sent_title && (
          <span className={s.was}>
            Renamed from <ReleaseName text={r.title} />
          </span>
        )}
        {r.would_title && (
          <span className={s.was}>
            Would be renamed to <ReleaseName text={r.would_title} />
          </span>
        )}
      </td>
      <td>{r.indexer_name ?? "A deleted indexer"}</td>
      <td className={ui.num}>{formatBytes(r.size)}</td>
      <td className={ui.num}>{r.seeders ?? NO_VALUE}</td>
      <td>{why(r)}</td>
    </tr>
  );
}

function Releases({ d }: { d: Detail }) {
  const [show, setShow] = useState<Show>("");
  const list = useMemo(() => d.releases.filter((r) => shown(r, show)), [d.releases, show]);
  if (d.releases.length === 0) {
    return <p className={ui.hint}>No release came back.</p>;
  }
  return (
    <>
      <div className={ui.toolbar} role="toolbar" aria-label="Release filters">
        <label className={ui.inline}>
          <span>Show</span>
          <Select value={show} onChange={(e) => setShow(e.target.value as Show)}>
            {SHOWS.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </Select>
        </label>
      </div>
      {list.length === 0 ? (
        <p className={ui.hint}>No release of this request matches.</p>
      ) : (
        <div className={s.releases}>
          <Table aria-label="Releases">
            <thead>
              <tr>
                <th scope="col">What happened</th>
                <th scope="col">Release</th>
                <th scope="col">Indexer</th>
                <th scope="col" className={ui.num}>
                  Size
                </th>
                <th scope="col" className={ui.num}>
                  Seeders
                </th>
                <th scope="col">Why</th>
              </tr>
            </thead>
            <tbody>
              {list.map((r, i) => (
                // Indexers do return exact duplicates; the position tells them apart (the list
                // is fixed once loaded).
                <ReleaseRow key={`${r.indexer_id}-${r.title}-${r.size}-${r.decision}-${i}`} r={r} />
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {d.truncated && (
        <p className={ui.hint}>
          More releases came back than are kept per request ({formatCount(d.releases.length)}{" "}
          shown); the totals above count all of them.
        </p>
      )}
    </>
  );
}

/**
 * What one request of an *arr got (docs/specs/indexer-proxy.md §8.6): each indexer's answer, the
 * indexers left out and why, and every release with what predatarr did to it.
 */
export function ArrRequestPage() {
  const { id } = useParams();
  const n = Number(id);
  const valid = Number.isSafeInteger(n) && n > 0;
  const detail = useQuery({
    queryKey: ["arr-request", n],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/indexers/requests/arr/{id}", { params: { path: { id: n } }, signal }),
      ),
    enabled: valid,
  });
  const d = detail.data;
  const crumbs = [
    { label: "Indexers", to: "/indexers" },
    { label: "Request log", to: "/indexers/requests" },
  ];
  // Expired from the log, or an id that never was: asking again cannot bring it back.
  const gone = !valid || (detail.error instanceof ApiError && detail.error.status === 404);
  if (!valid || (detail.isError && !d)) {
    return (
      <>
        <PageHeader crumbs={crumbs} title="Request" />
        {!gone ? (
          <ErrorState
            title="Could not load this request"
            error={detail.error}
            onRetry={() => void detail.refetch()}
          />
        ) : (
          <Card>
            <EmptyState title="No such request">
              It may have been removed: predatarr keeps at most 3,000 of these, for as long as Data
              retention in Settings says.
            </EmptyState>
          </Card>
        )}
      </>
    );
  }
  if (!d) {
    return (
      <>
        <PageHeader crumbs={crumbs} title="Request" />
        <Skeletons label="Loading the request…">
          <Skeleton height="4rem" />
          <Skeleton height="12rem" />
        </Skeletons>
      </>
    );
  }
  return (
    <>
      <PageHeader
        crumbs={crumbs}
        title={`${KIND_LABEL[d.kind] ?? d.kind} by ${d.instance_name}`}
        description={`${describeQuery(d.query)} · through ${d.entry_name} · ${formatDateTime(d.at)}`}
      />
      <Card>
        <dl className={s.summary} aria-label="Summary">
          <div>
            <dt>Asked</dt>
            <dd>
              <RelTime at={d.at} />
            </dd>
          </div>
          <div>
            <dt>Releases came back</dt>
            <dd>{formatCount(d.received)}</dd>
          </div>
          <div>
            <dt>Sent to {d.instance_name}</dt>
            <dd>{formatCount(d.sent)}</dd>
          </div>
          <div>
            <dt>Filtered out</dt>
            <dd>{formatCount(d.filtered)}</dd>
          </div>
          <div>
            <dt>Renamed</dt>
            <dd>{formatCount(d.renamed)}</dd>
          </div>
          <div>
            <dt>Too few seeders or no link</dt>
            <dd>{formatCount(d.dropped)}</dd>
          </div>
          <div>
            <dt>Answered in</dt>
            <dd>{formatMs(d.ms)}</dd>
          </div>
        </dl>
        {d.note === "later_page" && (
          <p className={ui.hint}>
            A later page of a search: predatarr sends a search whole on its first page, so nothing
            was asked.
          </p>
        )}
      </Card>

      {d.skipped.length > 0 && (
        <Card className={s.section}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Not asked</h2>
          <ul className={cx(s.section, s.list)} aria-label="Indexers not asked">
            {d.skipped.map((k) => (
              <li key={k.indexer_id}>
                <strong>{k.indexer_name ?? "A deleted indexer"}</strong>:{" "}
                {SKIP_TEXT[k.reason] ?? k.reason}
              </li>
            ))}
          </ul>
        </Card>
      )}

      {d.answers.length > 0 && (
        <Card className={s.section}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Indexers asked</h2>
          <div className={s.releases}>
            <Table aria-label="Indexers asked">
              <thead>
                <tr>
                  <th scope="col">Indexer</th>
                  <th scope="col">Asked as</th>
                  <th scope="col">Answer</th>
                  <th scope="col" className={ui.num}>
                    Releases
                  </th>
                  <th scope="col" className={ui.num}>
                    Time
                  </th>
                </tr>
              </thead>
              <tbody>
                {d.answers.map((a) => (
                  <tr key={a.id}>
                    <td>
                      <Link to={`/indexers/requests?indexer=${a.indexer_id}`}>
                        {a.indexer_name}
                      </Link>
                    </td>
                    <td className={s.title}>{describeQuery(a.query)}</td>
                    <td>
                      {ORIGIN_TEXT[a.origin] ?? a.origin}
                      {a.error && <span className={s.was}>{errorText(a.error)}</span>}
                    </td>
                    <td className={ui.num}>{formatCount(a.releases + a.filtered)}</td>
                    <td className={ui.num}>{formatMs(a.ms)}</td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        </Card>
      )}

      {d.kind !== "caps" && (
        <Card className={s.section}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>Releases</h2>
          <Releases d={d} />
        </Card>
      )}
    </>
  );
}
