/**
 * "Search all NZBs": every NZB predatarr holds in one list, to find by name and to watch or download
 * (spec nzb-library.md, Searching everything stored). That is the library's entries in all folders and
 * the NZBs the manual search kept (indexer-proxy.md §8.8), which no page showed before.
 */
import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { api, baseUrl, unwrap, type Schemas } from "../../api/client";
import {
  Button,
  buttonClass,
  Chip,
  ErrorState,
  ErrorText,
  Loading,
  Modal,
  RelTime,
  ui,
} from "../../components/ui";
import { formatBytes, formatCount, plural } from "../../lib/format";
import { named, pathTo, type NzbEntry, type NzbFolder } from "./model";
import s from "./NzbLibrary.module.css";

export type KeptNzb = Schemas["KeptNzb"];

export const KEPT_NZBS_KEY = ["kept-nzbs"] as const;

/** Rows drawn at most: more words narrow a longer list faster than scrolling does. */
export const FIND_ROWS = 50;

/** One stored NZB: an entry of the library, or one the manual search kept. */
export type Stored =
  | { kind: "library"; at: number; name: string; entry: NzbEntry }
  | { kind: "kept"; at: number; name: string; kept: KeptNzb };

/**
 * Everything stored, newest first. A kept NZB that was saved to the library is listed once, as its
 * entry: that one has the folder, the poster and the place.
 */
export function stored(entries: NzbEntry[], kept: KeptNzb[]): Stored[] {
  const ids = new Set(entries.map((e) => e.id));
  const all: Stored[] = [
    ...entries.map((entry) => ({
      kind: "library" as const,
      at: entry.saved_at,
      name: entry.name,
      entry,
    })),
    ...kept
      .filter((k) => k.library_id == null || !ids.has(k.library_id))
      .map((k) => ({ kind: "kept" as const, at: k.kept_at, name: k.name, kept: k })),
  ];
  return all.sort((a, b) => b.at - a.at);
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
  const kept = useQuery({
    queryKey: KEPT_NZBS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/kept-nzbs", { signal })),
  });
  // The words stay in the browser, as the page's own filter does: they are parts of release names.
  const [words, setWords] = useState("");
  const play = useMutation({
    mutationFn: (key: string) =>
      unwrap(api.POST("/api/v1/kept-nzbs/{key}/stream", { params: { path: { key } } })),
    onSuccess: (stream) => {
      onClose();
      void navigate(`/watch/${encodeURIComponent(stream.id)}?from=library`);
    },
  });
  const all = stored(entries, kept.data ?? []);
  const found = all.filter((n) => named(n.name, words));
  const folderOf = (id: number) =>
    pathTo(folders, id)
      .map((f) => f.name)
      .join(" / ");
  return (
    <Modal
      open
      wide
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
        <span className={ui.hint} aria-live="polite">
          {kept.isPending
            ? "Loading…"
            : words.trim()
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
            : "No stored NZB has all of these words in its name."}
        </p>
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
