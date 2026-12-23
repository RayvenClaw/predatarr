/** `/storage`: what fills the disks, by title, quality, target and instance (docs/specs/storage.md). */
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { InstanceSelect } from "../../components/InstanceSelect";
import { LoadMore } from "../../components/LoadMore";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  Card,
  cx,
  EmptyState,
  ErrorState,
  Loading,
  PageHeader,
  Select,
  Table,
  ui,
} from "../../components/ui";
import { formatBytes, NO_VALUE, plural } from "../../lib/format";
import { libraryKeys } from "../library/queries";
import s from "./Storage.module.css";

type Group = Schemas["StorageGroup"];
type Title = Schemas["StorageTitle"];

const SORTS = [
  { value: "size", label: "Largest first" },
  { value: "rate", label: "Most per hour" },
  { value: "extra", label: "Furthest above usual" },
] as const;
type Sort = (typeof SORTS)[number]["value"];

const id = (raw: string | null, least: number) => {
  const n = raw ? Number(raw) : NaN;
  return Number.isSafeInteger(n) && n >= least ? n : null;
};

function readFilters(p: URLSearchParams) {
  const media = p.get("media");
  return {
    instance: id(p.get("instance"), 1),
    // 0 stands for the titles no target judges.
    target: id(p.get("target"), 0),
    quality: (p.get("quality") ?? "").slice(0, 128),
    media: media === "movie" || media === "series" ? media : "",
    q: (p.get("q") ?? "").replace(/\p{Cc}/gu, "").slice(0, 200),
    sort: SORTS.find((o) => o.value === p.get("sort"))?.value ?? ("size" as Sort),
  };
}

/** Groups shown before "Show all". */
const FEW = 6;

const rate = (perHour: number | null | undefined) =>
  perHour ? `${formatBytes(perHour)}/h` : NO_VALUE;

/** Files added up under each name; pressing one shows only its titles, pressing it again all. */
function Groups({
  title,
  groups,
  chosen,
  onChoose,
}: {
  title: string;
  groups: Group[];
  chosen: string | null;
  onChoose: (key: string | null) => void;
}) {
  const [all, setAll] = useState(false);
  const keyOf = (g: Group) => (g.id == null ? g.name : String(g.id));
  // The chosen one stays in view, however small.
  const shown = all ? groups : groups.filter((g, i) => i < FEW || keyOf(g) === chosen);
  const most = Math.max(1, ...groups.map((g) => g.bytes));
  return (
    <section aria-label={title}>
      <h2 className={ui.eyebrow}>{title}</h2>
      <ul className={s.groups}>
        {shown.map((g) => {
          const key = keyOf(g);
          return (
            <li key={key}>
              <button
                type="button"
                className={cx(s.group, key === chosen && s.chosen)}
                aria-pressed={key === chosen}
                onClick={() => onChoose(key === chosen ? null : key)}
              >
                <span className={s.name}>{g.name}</span>
                <span className={ui.num}>{formatBytes(g.bytes)}</span>
                <span className={s.bar} aria-hidden="true">
                  <span style={{ width: `${Math.max(1, (100 * g.bytes) / most)}%` }} />
                </span>
                <span className={s.meta}>
                  {plural(g.files, "file")}
                  {g.bytes_per_hour ? ` · ${rate(g.bytes_per_hour)}` : ""}
                </span>
              </button>
            </li>
          );
        })}
      </ul>
      {groups.length > FEW && (
        <Button size="sm" variant="ghost" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `Show all ${groups.length}`}
        </Button>
      )}
    </section>
  );
}

/** How the title compares with others of its quality; only a clear difference is worth a word. */
function Usual({ title: t }: { title: Title }) {
  if (t.times_usual == null) return <span className={ui.muted}>{NO_VALUE}</span>;
  if (t.times_usual < 1.5) return <span className={ui.muted}>Usual size</span>;
  return (
    <>
      <strong>{t.times_usual}× usual</strong>
      <span className={s.meta}>{formatBytes(t.extra_bytes)} more</span>
    </>
  );
}

export function StoragePage() {
  const [params, setParams] = useSearchParams();
  const f = readFilters(params);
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
  const query = {
    ...(f.instance !== null ? { instance: f.instance } : {}),
    ...(f.target !== null ? { target: f.target } : {}),
    ...(f.quality ? { quality: f.quality } : {}),
    ...(f.media ? { media: f.media } : {}),
    ...(f.q.trim() ? { q: f.q.trim() } : {}),
    sort: f.sort,
  };
  const q = useInfiniteQuery({
    queryKey: [...libraryKeys.all, "storage", query],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/library/storage", {
          params: { query: { ...query, offset: pageParam } },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => last.next_offset ?? undefined,
    placeholderData: keepPreviousData,
    // library.updated marks it stale when a file changes.
    staleTime: 5 * 60_000,
  });
  const head = q.data?.pages[0];
  const titles = q.data?.pages.flatMap((p) => p.titles) ?? [];
  const filtered =
    f.instance !== null || f.target !== null || !!(f.quality || f.media || f.q.trim());
  return (
    <>
      <PageHeader
        title="Storage"
        description={
          head
            ? `${plural(head.files, "file")} ${head.files === 1 ? "takes" : "take"} ${formatBytes(head.bytes)}${
                head.bytes_per_hour ? `, ${formatBytes(head.bytes_per_hour)} per hour of video` : ""
              }.`
            : "What fills your disks."
        }
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SearchBox
          id="storage-search"
          label="Search titles"
          placeholder="Search titles…"
          value={f.q}
          onChange={(v) => update("q", v, true)}
        />
        <Select
          aria-label="Type"
          value={f.media}
          onChange={(e) => update("media", e.target.value || null)}
        >
          <option value="">Movies and series</option>
          <option value="movie">Movies</option>
          <option value="series">Series</option>
        </Select>
        <InstanceSelect
          aria-label="Instance"
          value={f.instance}
          onChange={(i) => update("instance", i === null ? null : String(i))}
        />
        <Select
          aria-label="Order"
          value={f.sort}
          onChange={(e) => update("sort", e.target.value === "size" ? null : e.target.value)}
        >
          {SORTS.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </Select>
      </div>
      {q.isPending && <Loading />}
      {q.isError && !q.isFetchNextPageError && (
        <ErrorState
          title="Could not load the storage"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {head && (head.qualities.length > 0 || head.targets.length > 0) && (
        <Card aria-label="Where the space goes">
          <div className={s.columns}>
            <Groups
              title="By quality"
              groups={head.qualities}
              chosen={f.quality || null}
              onChoose={(k) => update("quality", k)}
            />
            <div className={s.stack}>
              <Groups
                title="By target"
                groups={head.targets}
                chosen={f.target === null ? null : String(f.target)}
                onChoose={(k) => update("target", k)}
              />
              {(head.instances.length > 1 || f.instance !== null) && (
                <Groups
                  title="By instance"
                  groups={head.instances}
                  chosen={f.instance === null ? null : String(f.instance)}
                  onChoose={(k) => update("instance", k)}
                />
              )}
            </div>
          </div>
        </Card>
      )}
      {head && titles.length === 0 && !q.isPlaceholderData && (
        <EmptyState title={filtered ? "No file matches" : "No files yet"}>
          {filtered
            ? "Change the search or the filters."
            : "The files of your movies and series show here after the first sync."}
        </EmptyState>
      )}
      {head && titles.length > 0 && (
        <Card aria-labelledby="storage-titles" aria-busy={q.isPlaceholderData || undefined}>
          <h2 id="storage-titles" className={ui.cardTitle}>
            {plural(head.total, "title")}
          </h2>
          <p className={ui.hint}>
            “Usual” is the middle of all your files of the same type, quality and length. A title
            far above it can often be replaced by a smaller release.
          </p>
          <div className={ui.tableWrap}>
            <Table aria-label="Titles">
              <thead>
                <tr>
                  <th scope="col">Title</th>
                  <th scope="col" className={ui.num}>
                    Size
                  </th>
                  <th scope="col" className={ui.num}>
                    Per hour
                  </th>
                  <th scope="col">Compared</th>
                  <th scope="col">Quality</th>
                </tr>
              </thead>
              <tbody>
                {titles.map((t) => (
                  <tr key={t.id}>
                    <th scope="row">
                      <Link to={`/library/${t.id}`}>
                        {t.title}
                        {t.year ? ` (${t.year})` : ""}
                      </Link>
                      <span className={s.meta}>
                        {t.instance_name}
                        {t.media === "series" && ` · ${plural(t.files, "file")}`}
                      </span>
                    </th>
                    <td className={ui.num}>{formatBytes(t.bytes)}</td>
                    <td className={ui.num}>{rate(t.bytes_per_hour)}</td>
                    <td>
                      <Usual title={t} />
                    </td>
                    <td>
                      {t.qualities[0] ?? NO_VALUE}
                      {t.qualities.length > 1 && (
                        <span className={s.meta}>and {t.qualities.length - 1} more</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
          <LoadMore query={q} />
        </Card>
      )}
    </>
  );
}
