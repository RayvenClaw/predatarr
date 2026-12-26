import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  EmptyState,
  ErrorState,
  Loading,
  RelTime,
  Select,
  Table,
  cx,
  ui,
} from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import { LANGUAGES_UNKNOWN, QUALITY_UNREAD } from "./filterReasons";
import s from "./Indexers.module.css";

type Diagnostics = Schemas["FilterDiagReport"];
type Count = Schemas["FilterDiagCount"];
type Sample = Schemas["FilterDiagSample"];

/** The rules that could not decide (spec §7.1's routes). */
const ROUTE: Record<string, string> = {
  quality_unparsed: "The quality in the name could not be read",
  quality_not_listed: "The quality is not in a judging profile",
  score: "The score depends on a format that could not be decided",
  upgrade_release_quality: "Whether the quality is an upgrade",
  upgrade_file_quality: "The quality of the file on disk",
  upgrade_revision: "The revision of the file on disk",
  upgrade_score: "Whether the score is an upgrade",
  size_runtime: "The size, as the length of the item is not known",
  size_quality_not_listed: "The size, as the instance lists none for the quality",
  release_profile_indexer: "A release profile for one indexer, as the one asking is not known",
  release_profile_word: "A word of a release profile that could not be decided",
  no_profiles: "No profile could judge it",
};

const SCOPE: Record<string, string> = {
  rss: "RSS",
  rss_item: "RSS, by the item named",
  text_search: "Text searches",
  id_not_in_library: "Ids not in the library",
  item_without_profile: "Items without a known profile",
  season_search: "Season searches",
  item_without_file: "Items without a usable file",
  item_with_file: "Items with a file",
};

/** The examples' keys say what they are an example of: `route:score`, `format:12`, … */
function keyText(key: string, d: Diagnostics): string {
  const [kind, rest = ""] = key.split(/:(.*)/s);
  if (kind === "route") return ROUTE[rest] ?? rest;
  if (kind === "format") {
    const f = d.formats.find((x) => String(x.id) === rest);
    return `Format ${f?.name || rest}`;
  }
  if (kind === "quality") return `Quality not read: ${QUALITY_UNREAD[rest] ?? rest}`;
  if (kind === "not_listed") return `Not in a profile: ${rest}`;
  if (kind === "languages") return `Languages: ${LANGUAGES_UNKNOWN[rest] ?? rest}`;
  return key;
}

function Counts({
  title,
  rows,
  text = (k) => k,
}: {
  title: string;
  rows: Count[];
  text?: (key: string) => string;
}) {
  if (rows.length === 0) return null;
  return (
    <Table aria-label={title}>
      <thead>
        <tr>
          <th scope="col">{title}</th>
          <th scope="col" className={ui.num}>
            Releases
          </th>
        </tr>
      </thead>
      <tbody>
        {rows.map((c) => (
          <tr key={c.key}>
            <td className={ui.cellLong}>{text(c.key)}</td>
            <td className={ui.num}>{formatCount(c.count)}</td>
          </tr>
        ))}
      </tbody>
    </Table>
  );
}

function Samples({ label, rows }: { label: string; rows: Sample[] }) {
  if (rows.length === 0) return <EmptyState title="No release to show" />;
  return (
    <ul className={cx(ui.list, ui.divided)} aria-label={label}>
      {rows.map((x, n) => (
        <li key={`${x.at}-${n}`} className={s.sample}>
          <code className={s.sampleTitle}>{x.title}</code>
          <span className={ui.hint}>
            <RelTime at={x.at} /> · {SCOPE[x.scope] ?? x.scope} ·{" "}
            {x.quality ??
              `quality not read: ${QUALITY_UNREAD[x.quality_unparsed ?? ""] ?? x.quality_unparsed ?? "no reason given"}`}
            {x.group ? ` · ${x.group}` : ""}
            {x.languages
              ? ` · ${x.languages.join(", ")}`
              : x.languages_unknown
                ? ` · languages unknown: ${LANGUAGES_UNKNOWN[x.languages_unknown] ?? x.languages_unknown}`
                : ""}
            {x.item ? ` · ${x.item}` : ""}
          </span>
          {x.profiles.map((p) => (
            <span key={p.id} className={ui.hint}>
              {p.name}: score {formatCount(p.score_low)}
              {p.score_high !== p.score_low ? ` to ${formatCount(p.score_high)}` : ""}, needs{" "}
              {formatCount(p.min_format_score)}
              {p.doubts.length > 0 &&
                `; not sure: ${p.doubts.map((d) => ROUTE[d] ?? d).join("; ")}`}
              {p.formats.map(
                (f) => `; ${f.name} (${f.score > 0 ? "+" : ""}${f.score}): ${f.unknown.join(", ")}`,
              )}
            </span>
          ))}
        </li>
      ))}
    </ul>
  );
}

function useDiagnostics(id: number, samples: string | null) {
  return useQuery({
    queryKey: ["release-filter-diagnostics", id, samples],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/release-filter/diagnostics", {
          params: { path: { id }, query: { recent: 10, ...(samples ? { samples } : {}) } },
          signal,
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

function Examples({ id, d }: { id: number; d: Diagnostics }) {
  const [key, setKey] = useState("");
  const picked = useDiagnostics(id, key || null);
  const rows = key ? (picked.data?.samples[key] ?? []) : [];
  if (d.sample_keys.length === 0) return null;
  return (
    <div className={s.stack}>
      <label className={ui.inline}>
        <span>Examples of</span>
        <Select value={key} onChange={(e) => setKey(e.target.value)}>
          <option value="">Choose a reason</option>
          {d.sample_keys.map((k) => (
            <option key={k.key} value={k.key}>
              {keyText(k.key, d)} ({k.count})
            </option>
          ))}
        </Select>
      </label>
      {key && picked.isError && (
        <ErrorState
          title="Could not load the examples"
          error={picked.error}
          onRetry={() => void picked.refetch()}
        />
      )}
      {key && picked.data && <Samples label={`Examples: ${keyText(key, d)}`} rows={rows} />}
    </div>
  );
}

function Report({ id }: { id: number }) {
  const diag = useDiagnostics(id, null);
  if (diag.isPending) return <Loading />;
  if (diag.isError) {
    // 404: nothing was judged since the server started.
    return diag.error && "status" in diag.error && diag.error.status === 404 ? (
      <EmptyState title="Nothing judged since predatarr started">
        These counts are kept in memory and start again with every restart.
      </EmptyState>
    ) : (
      <ErrorState
        title="Could not load the diagnostics"
        error={diag.error}
        onRetry={() => void diag.refetch()}
      />
    );
  }
  const d = diag.data;
  const scopes = Object.entries(d.scopes);
  const judged = scopes.reduce((n, [, t]) => n + t.judged, 0);
  const alone = new Map(d.only.map((c) => [c.key, c.count]));
  return (
    <div className={s.stack}>
      <p className={cx(ui.hint, ui.flush)}>
        Since <RelTime at={d.since} />: {plural(d.unsure, "release")} kept because something about
        them could not be judged for sure, of {formatCount(judged)} judged. Kept in memory: a
        restart starts the count again.
      </p>
      <Table aria-label="Releases by kind of search">
        <thead>
          <tr>
            <th scope="col">Search</th>
            <th scope="col" className={ui.num}>
              Judged
            </th>
            <th scope="col" className={ui.num}>
              Removed
            </th>
            <th scope="col" className={ui.num}>
              Kept, sure
            </th>
            <th scope="col" className={ui.num}>
              Kept, not sure
            </th>
          </tr>
        </thead>
        <tbody>
          {scopes.map(([scope, t]) => (
            <tr key={scope}>
              <td>{SCOPE[scope] ?? scope}</td>
              <td className={ui.num}>{formatCount(t.judged)}</td>
              <td className={ui.num}>{formatCount(t.removed)}</td>
              <td className={ui.num}>{formatCount(t.kept_sure)}</td>
              <td className={ui.num}>{formatCount(t.kept_unsure)}</td>
            </tr>
          ))}
        </tbody>
      </Table>
      <Counts
        title="What could not be decided"
        rows={d.routes}
        text={(k) => {
          const only = alone.get(k);
          return `${ROUTE[k] ?? k}${only ? ` (the only doubt for ${formatCount(only)})` : ""}`;
        }}
      />
      <Counts
        title="Why the quality could not be read"
        rows={d.quality_unparsed}
        text={(k) => QUALITY_UNREAD[k] ?? k}
      />
      <Counts title="Qualities no judging profile lists" rows={d.quality_not_listed} />
      <Counts
        title="Why the languages were not known"
        rows={d.languages_unknown}
        text={(k) => LANGUAGES_UNKNOWN[k] ?? k}
      />
      <Counts
        title="Why the upgrade rule could not decide"
        rows={d.upgrade}
        text={(k) => ROUTE[k] ?? k}
      />
      {d.formats.length > 0 && (
        <Table aria-label="Custom formats left undecided">
          <thead>
            <tr>
              <th scope="col">Custom format</th>
              <th scope="col" className={ui.num}>
                Undecided
              </th>
              <th scope="col" className={ui.num}>
                The only doubt
              </th>
              <th scope="col">Conditions it could not check</th>
            </tr>
          </thead>
          <tbody>
            {d.formats.map((f) => (
              <tr key={f.id}>
                <td>{f.name || `#${f.id}`}</td>
                <td className={ui.num}>{formatCount(f.unknown)}</td>
                <td className={ui.num}>{formatCount(f.only)}</td>
                <td className={ui.cellLong}>
                  {f.conditions
                    .slice(0, 3)
                    .map((c) => `${c.key} ×${formatCount(c.count)}`)
                    .join("; ")}
                </td>
              </tr>
            ))}
          </tbody>
        </Table>
      )}
      <Counts
        title="Profiles that could not decide"
        rows={d.profiles.map((p) => ({ key: p.name ?? `#${p.id}`, count: p.unsure }))}
      />
      <Examples id={id} d={d} />
      <h4 className={ui.flush}>The last releases kept unsure</h4>
      <Samples label="The last releases kept unsure" rows={d.recent} />
    </div>
  );
}

/**
 * Why releases stay unsure (docs/specs/release-filter.md §7.1): what to teach the filter or a
 * profile next. Loaded when opened.
 */
export function FilterDiagnostics({ id }: { id: number }) {
  const [open, setOpen] = useState(false);
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>Why releases stay unsure</summary>
      {open && <Report id={id} />}
    </details>
  );
}
