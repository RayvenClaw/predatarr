/**
 * Add a title: search Radarr's and Sonarr's metadata by name, see the posters and facts they
 * hold, add the title to one of them and start a search, all without opening either. The page
 * keeps nothing of its own: the *arr stays the library, predatarr only drives it.
 */
import { useState, type FormEvent } from "react";
import { Link, useSearchParams } from "react-router";
import { useInstances } from "../../api/queries";
import {
  Button,
  buttonClass,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
  Select,
  ui,
} from "../../components/ui";
import { plural } from "../../lib/format";
import { AddDialog } from "./AddDialog";
import {
  posterUrl,
  releasesLink,
  TERM_MAX,
  TERM_MIN,
  useLookup,
  useSearchTitle,
  type LookupKind,
  type LookupTitle,
} from "./queries";
import s from "./Add.module.css";

const KINDS: { value: LookupKind; label: string }[] = [
  { value: "all", label: "Movies and series" },
  { value: "movie", label: "Movies" },
  { value: "series", label: "Series" },
];

const kindOf = (raw: string | null): LookupKind =>
  raw === "movie" || raw === "series" ? raw : "all";

function Poster({ title }: { title: LookupTitle }) {
  const [failed, setFailed] = useState(false);
  if (!title.poster || failed) {
    return (
      <div className={s.noPoster} aria-hidden="true">
        {title.kind === "movie" ? "Movie" : "Series"}
      </div>
    );
  }
  return (
    <img
      className={s.poster}
      src={posterUrl(title.poster)}
      alt=""
      loading="lazy"
      decoding="async"
      onError={() => setFailed(true)}
    />
  );
}

function TitleCard({ title, onAdd }: { title: LookupTitle; onAdd: (t: LookupTitle) => void }) {
  const searchNow = useSearchTitle();
  const have = title.instances.filter((i) => i.arr_id);
  const lacking = title.instances.filter((i) => !i.arr_id);
  const facts = [
    title.year,
    title.kind === "movie" ? "Movie" : "Series",
    title.seasons ? plural(title.seasons, "season", "seasons") : null,
    title.runtime ? `${title.runtime} min` : null,
    title.studio,
    title.status,
  ].filter(Boolean);
  return (
    <li className={s.card} aria-label={title.title}>
      <Poster title={title} />
      <div className={s.body}>
        <h2 className={s.name}>
          {title.title}
          {title.year ? <small> ({title.year})</small> : null}
        </h2>
        <p className={s.facts}>
          {facts.join(" · ")}
          {title.rating ? ` · ★ ${title.rating.toFixed(1)}` : ""}
        </p>
        {title.genres.length > 0 && <p className={s.facts}>{title.genres.join(", ")}</p>}
        {title.overview && <p className={s.overview}>{title.overview}</p>}
        <div className={s.chips}>
          {have.map((i) => (
            <Chip key={i.instance_id} tone="ok">
              In {i.name}
            </Chip>
          ))}
        </div>
        <ErrorText error={searchNow.error} />
        {searchNow.isSuccess && (
          <p className={ui.hint} role="status">
            The search has started. Its grabs show in the instance's queue.
          </p>
        )}
        <div className={s.actions}>
          {lacking.length > 0 && (
            <Button variant="primary" size="sm" onClick={() => onAdd(title)}>
              Add…
            </Button>
          )}
          {have.map((i) => (
            <span key={i.instance_id} className={s.haveActions}>
              {i.library_id ? (
                <Link className={buttonClass("secondary", "sm")} to={`/library/${i.library_id}`}>
                  Open{have.length > 1 ? ` (${i.name})` : ""}
                </Link>
              ) : null}
              <Button
                size="sm"
                busy={searchNow.isPending}
                disabled={searchNow.isPending || !i.arr_id}
                onClick={() =>
                  i.arr_id && searchNow.mutate({ instance_id: i.instance_id, arr_id: i.arr_id })
                }
              >
                {have.length > 1 ? `Search in ${i.name}` : "Search now"}
              </Button>
            </span>
          ))}
          <Link className={buttonClass("secondary", "sm")} to={releasesLink(title)}>
            Find releases
          </Link>
        </div>
      </div>
    </li>
  );
}

export function AddTitlePage() {
  const [params, setParams] = useSearchParams();
  const term = (params.get("q") ?? "").trim().slice(0, TERM_MAX);
  const kind = kindOf(params.get("kind"));
  const [text, setText] = useState(term);
  const [chosen, setChosen] = useState<LookupKind>(kind);
  const [adding, setAdding] = useState<LookupTitle | null>(null);
  const instances = useInstances();
  const found = useLookup(term, kind);
  const connected = (instances.data ?? []).filter((i) => i.enabled);
  const none = instances.data !== undefined && connected.length === 0;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const next = text.trim();
    if (next.length < TERM_MIN) return;
    setParams({ q: next, ...(chosen === "all" ? {} : { kind: chosen }) });
  };

  return (
    <>
      <PageHeader
        title="Add a title"
        description="Search a movie or series by name, add it to Radarr or Sonarr and start a search, without opening either."
      />
      <form className={s.form} role="search" aria-label="Find a title" onSubmit={submit}>
        <label className={s.query}>
          <span className="visually-hidden">Title</span>
          <input
            className={ui.input}
            type="search"
            name="q"
            autoComplete="off"
            enterKeyHint="search"
            placeholder="Title or id, e.g. tmdb:603"
            maxLength={TERM_MAX}
            value={text}
            onChange={(e) => setText(e.target.value)}
            data-autofocus
          />
        </label>
        <Select
          aria-label="Look for"
          value={chosen}
          onChange={(e) => setChosen(kindOf(e.target.value))}
        >
          {KINDS.map((k) => (
            <option key={k.value} value={k.value}>
              {k.label}
            </option>
          ))}
        </Select>
        <Button type="submit" variant="primary" busy={found.isFetching && term !== ""}>
          Search
        </Button>
      </form>
      {none && (
        <EmptyState
          title="No Radarr or Sonarr is connected"
          action={
            <Link className={buttonClass("primary")} to="/instances">
              Connect one
            </Link>
          }
        >
          Titles are found through the metadata of Radarr and Sonarr, and added to them.
        </EmptyState>
      )}
      {!none && term === "" && (
        <p className={ui.hint}>
          Type at least {TERM_MIN} characters, or an id such as tmdb:603, tvdb:81189 or
          imdb:tt0133093. predatarr asks every enabled Radarr and Sonarr, so the posters and facts
          are the ones you would see there.
        </p>
      )}
      {term !== "" && found.isPending && found.fetchStatus !== "idle" && <Loading />}
      {found.isError && (
        <ErrorState
          title="The search failed"
          error={found.error}
          onRetry={() => void found.refetch()}
        />
      )}
      {found.data && (
        <>
          {found.data.problems.map((p) => (
            <p key={p.instance_id} className={ui.hint} role="alert">
              {p.name} did not answer ({p.code.replaceAll("_", " ")}), so its titles may be missing.
            </p>
          ))}
          {found.data.results.length === 0 ? (
            <EmptyState title={`Nothing found for “${term}”`}>
              {found.data.asked === 0
                ? "No enabled instance of that kind to ask."
                : "Try the original title, or an id such as tmdb:603."}
            </EmptyState>
          ) : (
            <>
              <p className={ui.hint} aria-live="polite">
                {plural(found.data.results.length, "title", "titles")} for “{term}”.
              </p>
              <ul className={s.list} aria-label="Titles">
                {found.data.results.map((t) => (
                  <TitleCard
                    key={`${t.kind}-${t.tmdb_id ?? t.tvdb_id}`}
                    title={t}
                    onAdd={setAdding}
                  />
                ))}
              </ul>
            </>
          )}
        </>
      )}
      {adding && <AddDialog title={adding} onClose={() => setAdding(null)} />}
    </>
  );
}
