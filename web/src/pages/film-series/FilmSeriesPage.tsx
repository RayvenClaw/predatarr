/** `/film-series`: film series with parts missing from the library (docs/specs/film-series.md). */
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { InstanceSelect } from "../../components/InstanceSelect";
import { LoadMore } from "../../components/LoadMore";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  buttonClass,
  Card,
  Checkbox,
  Chip,
  EmptyState,
  ErrorState,
  Loading,
  PageHeader,
  Select,
  ui,
} from "../../components/ui";
import { plural } from "../../lib/format";
import { AddDialog } from "../add/AddDialog";
import { Poster } from "../add/Poster";
import { libraryKeys } from "../library/queries";
import s from "./FilmSeries.module.css";

type Collection = Schemas["FilmCollection"];
type Part = Schemas["CollectionPart"];

function PartCard({ part, onAdd }: { part: Part; onAdd: () => void }) {
  const { film } = part;
  const page = film.instances.find((i) => i.library_id)?.library_id;
  return (
    <li className={s.part} aria-label={film.title}>
      <Poster title={film} />
      <span className={s.name}>
        {page ? <Link to={`/library/${page}`}>{film.title}</Link> : film.title}
        <span className={s.year}>{film.year ?? "No date yet"}</span>
      </span>
      {part.owned ? (
        <Chip tone={part.has_file ? "ok" : "neutral"}>
          {part.has_file ? "In the library" : "No file yet"}
        </Chip>
      ) : (
        <>
          {!part.out && <Chip tone="neutral">Not out yet</Chip>}
          <Button size="sm" variant="primary" aria-label={`Add ${film.title}…`} onClick={onAdd}>
            Add…
          </Button>
        </>
      )}
    </li>
  );
}

function SeriesCard({
  collection: c,
  onAdd,
}: {
  collection: Collection;
  onAdd: (part: Part) => void;
}) {
  const id = `film-series-${c.tmdb_id}`;
  return (
    <Card aria-labelledby={id}>
      <h2 id={id} className={ui.cardTitle}>
        {c.title}
      </h2>
      <p className={ui.hint}>
        {c.owned} of {plural(c.owned + c.missing, "film")} in the library
        {c.presets.some((p) => p.monitored) && ". Radarr adds the missing ones by itself"}.
      </p>
      <ul className={s.parts}>
        {c.parts.map((p) => (
          <PartCard key={p.film.tmdb_id} part={p} onAdd={() => onAdd(p)} />
        ))}
      </ul>
    </Card>
  );
}

export function FilmSeriesPage() {
  const [params, setParams] = useSearchParams();
  const [adding, setAdding] = useState<{ part: Part; from: Collection } | null>(null);
  const instance = Number(params.get("instance"));
  const f = {
    instance: Number.isSafeInteger(instance) && instance > 0 ? instance : null,
    q: (params.get("q") ?? "").replace(/\p{Cc}/gu, "").slice(0, 200),
    upcoming: params.get("upcoming") === "1",
    title: params.get("sort") === "title",
  };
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
    ...(f.q.trim() ? { q: f.q.trim() } : {}),
    ...(f.upcoming ? { upcoming: true } : {}),
    ...(f.title ? { sort: "title" } : {}),
  };
  const q = useInfiniteQuery({
    // In the library family: a film that was added leaves the list once the sync has stored it.
    queryKey: [...libraryKeys.all, "film-series", query],
    queryFn: ({ pageParam, signal }) =>
      unwrap(
        api.GET("/api/v1/collections", {
          params: { query: { ...query, offset: pageParam } },
          signal,
        }),
      ),
    initialPageParam: 0,
    getNextPageParam: (last) => last.next_offset ?? undefined,
    placeholderData: keepPreviousData,
    staleTime: 60_000,
  });
  const head = q.data?.pages[0];
  const list = q.data?.pages.flatMap((p) => p.collections) ?? [];
  const nobody = head?.asked === 0;
  return (
    <>
      <PageHeader
        title="Film series"
        description={
          head && head.total > 0
            ? `${plural(head.missing, "film")} missing from ${plural(head.total, "series", "series")} you have a part of.`
            : "Parts that are missing from the film series in your library."
        }
      />
      <div className={ui.toolbar} role="toolbar" aria-label="Filters">
        <SearchBox
          id="film-series-search"
          label="Search film series"
          placeholder="Search series or films…"
          value={f.q}
          onChange={(v) => update("q", v, true)}
        />
        <InstanceSelect
          aria-label="Instance"
          kind="radarr"
          value={f.instance}
          onChange={(i) => update("instance", i === null ? null : String(i))}
        />
        <Select
          aria-label="Order"
          value={f.title ? "title" : ""}
          onChange={(e) => update("sort", e.target.value || null)}
        >
          <option value="">Fewest missing first</option>
          <option value="title">By name</option>
        </Select>
        <Checkbox
          label="Include films not out yet"
          checked={f.upcoming}
          onChange={(on) => update("upcoming", on ? "1" : null)}
        />
      </div>
      {q.isPending && <Loading />}
      {q.isError && !q.isFetchNextPageError && (
        <ErrorState
          title="Could not load the film series"
          stale={!!q.data}
          error={q.error}
          onRetry={() => void q.refetch()}
        />
      )}
      {head?.problems.map((p) => (
        <p key={p.instance_id} className={ui.hint} role="alert">
          {p.name} did not answer ({p.code.replaceAll("_", " ")}), so series may be missing or out
          of date.
        </p>
      ))}
      {head && list.length === 0 && !q.isPlaceholderData && (
        <EmptyState
          title={
            nobody
              ? "No Radarr is connected"
              : f.q
                ? "No film series matches"
                : "Nothing is missing"
          }
          action={
            nobody ? (
              <Link className={buttonClass("primary")} to="/instances">
                Connect one
              </Link>
            ) : undefined
          }
        >
          {nobody
            ? "Radarr knows which films belong together."
            : f.q
              ? "Try another word."
              : head.problems.length > 0
                ? "Nothing is known of the Radarr that did not answer."
                : "Every film series you have a part of is complete."}
        </EmptyState>
      )}
      <div className={s.list} aria-busy={q.isPlaceholderData || undefined}>
        {list.map((c) => (
          <SeriesCard
            key={c.tmdb_id}
            collection={c}
            onAdd={(part) => setAdding({ part, from: c })}
          />
        ))}
      </div>
      <LoadMore query={q} />
      {adding && (
        <AddDialog
          title={adding.part.film}
          presets={adding.from.presets}
          onClose={() => setAdding(null)}
        />
      )}
    </>
  );
}
