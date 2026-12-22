/**
 * "Search all NZBs": every NZB predatarr holds in one list, to find by name and to watch or download
 * (spec nzb-library.md, Searching everything stored). That is the library's entries in all folders and
 * the NZBs the manual search kept (indexer-proxy.md §8.8), which no page showed before.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { api, baseUrl, unwrap, type Schemas } from "../../api/client";
import {
  Button,
  buttonClass,
  Checkbox,
  Chip,
  ErrorState,
  ErrorText,
  Loading,
  Modal,
  RelTime,
  Select,
  ui,
} from "../../components/ui";
import { PictureStrip } from "../indexers/releaseImages";
import { formatBytes, formatCount, plural } from "../../lib/format";
import {
  CODEC_ORDER,
  factsOf,
  inSize,
  present,
  RESOLUTION_ORDER,
  SIZES,
  SOURCE_ORDER,
  type SizeId,
} from "./facts";
import { fetchPlayer, keepStarted } from "../watch/start";
import { Gallery } from "./Gallery";
import { named, pathTo, type NzbEntry, type NzbFolder } from "./model";
import s from "./NzbLibrary.module.css";

export type KeptNzb = Schemas["KeptNzb"];
type Picture = Schemas["ReleaseImage"];

export const KEPT_NZBS_KEY = ["kept-nzbs"] as const;

/** Rows drawn at most: more words narrow a longer list faster than scrolling does. */
export const FIND_ROWS = 50;

/** One stored NZB: an entry of the library, or one the manual search kept. */
export type Stored =
  | { kind: "library"; at: number; name: string; entry: NzbEntry; images: Picture[] }
  | { kind: "kept"; at: number; name: string; kept: KeptNzb; images: Picture[] };

/**
 * Everything stored, newest first. A kept NZB that was saved to the library is listed once, as its
 * entry: that one has the folder, the poster and the place, and the pictures the search loaded.
 */
export function stored(entries: NzbEntry[], kept: KeptNzb[]): Stored[] {
  const ids = new Set(entries.map((e) => e.id));
  const pictures = new Map<number, Picture[]>();
  for (const k of kept) {
    if (k.library_id != null && k.images.length > 0 && !pictures.has(k.library_id)) {
      pictures.set(k.library_id, k.images);
    }
  }
  const all: Stored[] = [
    ...entries.map((entry) => ({
      kind: "library" as const,
      at: entry.saved_at,
      name: entry.name,
      entry,
      images: pictures.get(entry.id) ?? [],
    })),
    ...kept
      .filter((k) => k.library_id == null || !ids.has(k.library_id))
      .map((k) => ({
        kind: "kept" as const,
        at: k.kept_at,
        name: k.name,
        kept: k,
        images: k.images,
      })),
  ];
  return all.sort((a, b) => b.at - a.at);
}

/** What the dialog had on screen when a watch page was opened from it. */
type FindMemory = {
  /** The page's history entry: Back returns to the same key, a fresh visit never does. */
  key: string;
  words: string;
  source: "all" | "library" | "kept";
  withPictures: boolean;
  indexer: string;
  resolution: string;
  source2: string;
  codec: string;
  size: SizeId | "";
  view: "list" | "gallery";
  at: number | null;
};
let memory: FindMemory | null = null;

/** True when the dialog should open again: Back from a watch page it was left for. */
export function findToResume(key: string): boolean {
  return memory?.key === key;
}

/** Forgets what a left dialog kept (tests share one history key). */
export function forgetFind(): void {
  memory = null;
}

export function FindDialog({
  entries,
  folders,
  onClose,
}: {
  entries: NzbEntry[];
  folders: NzbFolder[];
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const here = useLocation().key;
  const back = memory?.key === here ? memory : null;
  const kept = useQuery({
    queryKey: KEPT_NZBS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/kept-nzbs", { signal })),
  });
  // The words stay in the browser, as the page's own filter does: they are parts of release names.
  const [words, setWords] = useState(back?.words ?? "");
  const [source, setSource] = useState<"all" | "library" | "kept">(back?.source ?? "all");
  const [withPictures, setWithPictures] = useState(back?.withPictures ?? false);
  // Each filter is "" (any) or one value that exists among the stored NZBs.
  const [indexer, setIndexer] = useState(back?.indexer ?? "");
  const [resolution, setResolution] = useState(back?.resolution ?? "");
  const [source2, setSource2] = useState(back?.source2 ?? "");
  const [codec, setCodec] = useState(back?.codec ?? "");
  const [size, setSize] = useState<SizeId | "">(back?.size ?? "");
  const [view, setView] = useState<"list" | "gallery">(back?.view ?? "list");
  const [at, setAt] = useState<number | null>(back?.at ?? null);
  // Leaving for a watch page keeps all of this for the way back; any other close forgets it.
  const latest = useRef<FindMemory | null>(null);
  useEffect(() => {
    latest.current = {
      key: here,
      words,
      source,
      withPictures,
      indexer,
      resolution,
      source2,
      codec,
      size,
      view,
      at,
    };
  });
  // Used once: opened again, it is the dialog's own state that counts.
  useEffect(() => {
    memory = null;
  }, []);
  const toWatch = useRef(false);
  const leaveForWatch = () => {
    toWatch.current = true;
  };
  useEffect(
    () => () => {
      memory = toWatch.current ? latest.current : null;
    },
    [],
  );
  const queryClient = useQueryClient();
  const play = useMutation({
    onMutate: fetchPlayer,
    mutationFn: (key: string) =>
      unwrap(api.POST("/api/v1/kept-nzbs/{key}/stream", { params: { path: { key } } })),
    onSuccess: (stream) => {
      keepStarted(queryClient, stream);
      leaveForWatch();
      onClose();
      void navigate(`/watch/${encodeURIComponent(stream.id)}?from=library`);
    },
  });
  const all = stored(entries, kept.data ?? []);
  const rows = all.map((n) => ({
    n,
    facts: factsOf(n.name),
    indexer: n.kind === "kept" ? n.kept.indexer : n.entry.indexer,
    bytes: n.kind === "kept" ? n.kept.posted_bytes : n.entry.posted_bytes,
  }));
  const found = rows
    .filter(
      ({ n, facts, indexer: ix, bytes }) =>
        named(n.name, words) &&
        (source === "all" || n.kind === source) &&
        (!withPictures || n.images.length > 0) &&
        (!indexer || ix === indexer) &&
        (!resolution || facts.resolution === resolution) &&
        (!source2 || facts.source === source2) &&
        (!codec || facts.codec === codec) &&
        inSize(bytes, size),
    )
    .map((r) => r.n);
  const narrowed =
    words.trim() !== "" ||
    source !== "all" ||
    withPictures ||
    !!(indexer || resolution || source2 || codec || size);
  const reset = () => {
    setWords("");
    setSource("all");
    setWithPictures(false);
    setIndexer("");
    setResolution("");
    setSource2("");
    setCodec("");
    setSize("");
  };
  const options = {
    indexers: present(rows.map((r) => r.indexer)),
    resolutions: present(
      rows.map((r) => r.facts.resolution),
      RESOLUTION_ORDER,
    ),
    sources: present(
      rows.map((r) => r.facts.source),
      SOURCE_ORDER,
    ),
    codecs: present(
      rows.map((r) => r.facts.codec),
      CODEC_ORDER,
    ),
  };
  const watch = (n: Stored) => {
    if (n.kind === "kept") play.mutate(n.kept.key);
  };
  const folderOf = (id: number) =>
    pathTo(folders, id)
      .map((f) => f.name)
      .join(" / ");
  return (
    <Modal
      open
      wide
      full
      onOpenChange={(open) => !open && onClose()}
      title="Search all NZBs"
      description="Everything predatarr holds: the library's entries in every folder, and the NZBs your manual searches fetched."
      busy={play.isPending}
      footer={
        <Button disabled={play.isPending} onClick={onClose}>
          Close
        </Button>
      }
    >
      <div className={s.find}>
        <label htmlFor="nzb-find" className="visually-hidden">
          Search by name
        </label>
        <input
          id="nzb-find"
          data-autofocus
          className={ui.input}
          type="search"
          autoComplete="off"
          placeholder="Name contains…"
          maxLength={200}
          value={words}
          onChange={(e) => setWords(e.target.value)}
        />
        <Select
          aria-label="Show"
          value={source}
          onChange={(e) => setSource(e.target.value as typeof source)}
        >
          <option value="all">Everything</option>
          <option value="library">Library entries</option>
          <option value="kept">From searches</option>
        </Select>
        <Select
          aria-label="View"
          value={view}
          onChange={(e) => setView(e.target.value as typeof view)}
        >
          <option value="list">List</option>
          <option value="gallery">Gallery</option>
        </Select>
        <Checkbox label="With pictures" checked={withPictures} onChange={setWithPictures} />
        <div className={s.findFilters}>
          <Select aria-label="Indexer" value={indexer} onChange={(e) => setIndexer(e.target.value)}>
            <option value="">Any indexer</option>
            {options.indexers.map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </Select>
          <Select
            aria-label="Resolution"
            value={resolution}
            onChange={(e) => setResolution(e.target.value)}
          >
            <option value="">Any resolution</option>
            {options.resolutions.map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </Select>
          <Select aria-label="Source" value={source2} onChange={(e) => setSource2(e.target.value)}>
            <option value="">Any source</option>
            {options.sources.map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </Select>
          <Select aria-label="Codec" value={codec} onChange={(e) => setCodec(e.target.value)}>
            <option value="">Any codec</option>
            {options.codecs.map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </Select>
          <Select
            aria-label="Size"
            value={size}
            onChange={(e) => setSize(e.target.value as SizeId | "")}
          >
            <option value="">Any size</option>
            {SIZES.map((r) => (
              <option key={r.id} value={r.id}>
                {r.label}
              </option>
            ))}
          </Select>
          {narrowed && (
            <Button size="sm" onClick={reset}>
              Clear filters
            </Button>
          )}
        </div>
        <span className={ui.hint} aria-live="polite">
          {kept.isPending
            ? "Loading…"
            : narrowed
              ? `${formatCount(found.length)} of ${formatCount(all.length)} NZBs`
              : plural(all.length, "NZB", "NZBs")}
        </span>
      </div>
      {kept.error && (
        <ErrorState
          title="The NZBs kept from searches could not be loaded"
          error={kept.error}
          onRetry={() => void kept.refetch()}
        />
      )}
      {play.error && <ErrorText error={play.error} />}
      {kept.isPending && entries.length === 0 ? (
        <Loading />
      ) : found.length === 0 ? (
        <p className={s.findEmpty}>
          {all.length === 0
            ? "Nothing is stored yet. Play or download a release from the manual search and it is kept here."
            : "No stored NZB matches these words and filters."}
        </p>
      ) : view === "gallery" ? (
        <Gallery
          found={found}
          busyKey={play.isPending ? (play.variables ?? null) : null}
          at={at}
          setAt={setAt}
          onWatch={watch}
          onClose={() => {
            leaveForWatch();
            onClose();
          }}
        />
      ) : (
        <>
          <ul className={s.findList} aria-label="Stored NZBs">
            {found.slice(0, FIND_ROWS).map((n) => (
              <li key={n.kind === "library" ? `l${n.entry.id}` : n.kept.key}>
                <span className={s.release}>{n.name}</span>
                <span className={s.findMeta}>
                  {n.kind === "library" ? (
                    <>
                      <Chip tone="ok">Library</Chip>
                      <Link to={`/nzb-library?folder=${n.entry.folder_id}`} onClick={onClose}>
                        {folderOf(n.entry.folder_id) || "Folder"}
                      </Link>
                      {" · "}
                      {formatBytes(n.entry.posted_bytes)} · saved <RelTime at={n.at} />
                    </>
                  ) : (
                    <>
                      <Chip>From a search</Chip>
                      {n.kept.indexer} · {formatBytes(n.kept.posted_bytes)} · fetched{" "}
                      <RelTime at={n.at} />
                    </>
                  )}
                </span>
                <span className={s.findActions}>
                  {n.kind === "library" ? (
                    <Link
                      className={buttonClass("primary", "sm")}
                      to={`/watch/library/${n.entry.id}`}
                      onClick={leaveForWatch}
                      aria-label={`Watch ${n.name}`}
                    >
                      Watch
                    </Link>
                  ) : (
                    <Button
                      variant="primary"
                      size="sm"
                      busy={play.isPending && play.variables === n.kept.key}
                      disabled={play.isPending}
                      onClick={() => play.mutate(n.kept.key)}
                      aria-label={`Watch ${n.name}`}
                    >
                      Watch
                    </Button>
                  )}
                  <a
                    className={buttonClass("secondary", "sm")}
                    href={
                      n.kind === "library"
                        ? `${baseUrl()}/api/v1/nzb-library/${n.entry.id}/download`
                        : `${baseUrl()}/api/v1/kept-nzbs/${n.kept.key}/download`
                    }
                    download
                    aria-label={`Download ${n.name}`}
                  >
                    Download
                  </a>
                </span>
                {n.images.length > 0 && (
                  <span className={s.findPictures}>
                    <PictureStrip
                      title={n.name}
                      state={{
                        key: n.kind === "kept" ? n.kept.key : `library-${n.entry.id}`,
                        state: "done",
                        images: n.images,
                      }}
                    />
                  </span>
                )}
              </li>
            ))}
          </ul>
          {found.length > FIND_ROWS && (
            <p className={ui.hint}>
              The newest {FIND_ROWS} are shown. Type more of the name to find the rest.
            </p>
          )}
        </>
      )}
    </Modal>
  );
}
