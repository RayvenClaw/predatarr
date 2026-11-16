/**
 * The pictures posted in a release's NZB (docs/specs/indexer-proxy.md §8.8): loading them for one
 * release or for the chosen ones, following them while the server downloads them, the strip of
 * pictures under a release and the dialog that shows one large. The server keeps them, so a later
 * search shows them with no download.
 */
import { useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { api, baseUrl, unwrap, type Schemas } from "../../api/client";
import { Button, ErrorText, Modal, Spinner, ui } from "../../components/ui";
import type { FoundRelease } from "./searchModel";
import s from "./Search.module.css";

export type ReleaseImages = Schemas["ReleaseImages"];
type Picture = Schemas["ReleaseImage"];
/** What the server needs to name a release: its indexer and the token of its download link. */
export interface Ask {
  indexer: number;
  token: string;
}

/** Releases sent in one request, and keys asked about in one poll (the server's limits). */
const ASK_MAX = 100;
const POLL_KEYS = 200;
export const PICTURE_POLL_MS = 1500;

/** The release token is the last part of its download link. */
export const tokenOf = (download: string | null | undefined) => download?.split("/").pop();

/** A release whose pictures can be loaded: Usenet, with a link. */
export function askOf(r: FoundRelease): Ask | null {
  const token = tokenOf(r.download);
  return r.protocol === "usenet" && token ? { indexer: r.indexer_id, token } : null;
}

const PICTURE_ERROR: Record<string, string> = {
  link_expired: "The release link expired. Search again.",
  not_usenet: "Only Usenet releases have pictures to load.",
  grab_limit: "The indexer's download limit for today is spent.",
  nzb_unreachable: "The indexer did not hand out the NZB.",
  bad_nzb: "The indexer's NZB is not usable.",
  no_provider: "Set up a Usenet provider in the settings first.",
  providers_unavailable: "Your Usenet providers could not be reached.",
  needs_password: "The archive is encrypted and the indexer gave no password.",
  wrong_password: "None of the indexer's passwords opens the archive.",
  archive_unsupported: "The archive is packed in a way predatarr cannot read.",
  incomplete: "Parts of the archive are missing on your Usenet providers.",
  too_slow: "Opening the archive took too long. Try again later.",
};

export const pictureError = (code: string | null | undefined) =>
  (code && PICTURE_ERROR[code]) || "Something went wrong.";

const pending = (state: string | undefined) => state === "queued" || state === "loading";

/**
 * The pictures of the releases on the page: what the page said, what loading them said, then what
 * polling says while the server downloads them.
 */
export function useReleaseImages(releases: readonly FoundRelease[]) {
  // A release's key comes back from the request that loads it: its token names it until then.
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [states, setStates] = useState<Record<string, ReleaseImages>>({});
  const merge = (list: ReleaseImages[]) =>
    setStates((now) => {
      const next = { ...now };
      for (const r of list) if (r.key) next[r.key] = r;
      return next;
    });

  const load = useMutation({
    mutationFn: async (asks: Ask[]) => {
      const out: ReleaseImages[] = [];
      for (let i = 0; i < asks.length; i += ASK_MAX) {
        const body = { releases: asks.slice(i, i + ASK_MAX) };
        out.push(...(await unwrap(api.POST("/api/v1/search/images", { body }))).releases);
      }
      return out;
    },
    onSuccess: (out, asks) => {
      setKeys((now) => {
        const next = { ...now };
        // An expired link has no key: its answer is kept under the token instead.
        asks.forEach((a, i) => (next[a.token] = out[i]?.key || `token:${a.token}`));
        return next;
      });
      merge(out);
      setStates((now) => {
        const next = { ...now };
        asks.forEach((a, i) => {
          const r = out[i];
          if (r && !r.key) next[`token:${a.token}`] = r;
        });
        return next;
      });
    },
  });

  const stateOf = (r: FoundRelease): ReleaseImages | undefined => {
    const token = tokenOf(r.download);
    const key = (token && keys[token]) || r.images?.key;
    return (key && states[key]) || r.images || undefined;
  };

  const waiting = [
    ...new Set(
      releases.flatMap((r) => {
        const now = stateOf(r);
        return now?.key && pending(now.state) ? [now.key] : [];
      }),
    ),
  ]
    .sort()
    .slice(0, POLL_KEYS);
  // Each answer goes into the states as it comes: once a release is done its key leaves `waiting`,
  // and the query of the next set of keys would start without it.
  useQuery({
    queryKey: ["release-images", waiting],
    enabled: waiting.length > 0,
    queryFn: async ({ signal }) => {
      const out = await unwrap(
        api.POST("/api/v1/search/images/state", { body: { keys: waiting }, signal }),
      );
      merge(out.releases);
      return out;
    },
    refetchInterval: PICTURE_POLL_MS,
  });

  return {
    stateOf,
    load: (asks: Ask[]) => load.mutate(asks),
    loading: load.isPending,
    error: load.error,
  };
}

export type Pictures = ReturnType<typeof useReleaseImages>;

export const pictureUrl = (p: Picture) => `${baseUrl()}${p.url}`;

/** A release's pictures as one large picture at a time, the others a step away. */
function PictureDialog({
  pictures,
  start,
  title,
  onClose,
}: {
  pictures: Picture[];
  start: number;
  title: string;
  onClose: () => void;
}) {
  const [at, setAt] = useState(start);
  const [failed, setFailed] = useState<number | null>(null);
  const last = pictures.length - 1;
  const now = pictures[at];
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "ArrowLeft") setAt((n) => Math.max(0, n - 1));
      if (e.key === "ArrowRight") setAt((n) => Math.min(last, n + 1));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [last]);
  if (!now) return null;
  return (
    <Modal
      open
      wide
      onOpenChange={(open) => !open && onClose()}
      title={`Picture ${at + 1} of ${pictures.length}`}
      // A release name has no spaces to wrap at: unbroken it widened the dialog past its buttons.
      description={<span className={s.dialogName}>{title}</span>}
      footer={
        pictures.length > 1 && (
          <>
            <Button disabled={at === 0} onClick={() => setAt(at - 1)}>
              Previous
            </Button>
            <Button disabled={at === last} onClick={() => setAt(at + 1)}>
              Next
            </Button>
          </>
        )
      }
    >
      {failed === now.id ? (
        <p role="alert" className={s.pictureMissing}>
          This picture is no longer cached. Load the pictures again.
        </p>
      ) : (
        <img
          key={now.id}
          className={s.picture}
          src={pictureUrl(now)}
          alt={`Picture ${at + 1} of ${pictures.length}`}
          onError={() => setFailed(now.id)}
        />
      )}
    </Modal>
  );
}

/** Under a release's name: its pictures, or how loading them goes. Nothing if never asked for. */
export function PictureStrip({
  state,
  title,
}: {
  state: ReleaseImages | undefined;
  title: string;
}) {
  const [open, setOpen] = useState<number | null>(null);
  if (!state || state.state === "none") return null;
  if (pending(state.state)) {
    const of = state.total ? ` ${state.done ?? 0} of ${state.total}` : "";
    return (
      <span className={s.pictureNote} role="status">
        <Spinner />
        {state.state === "queued" ? "Pictures queued…" : `Loading pictures…${of}`}
      </span>
    );
  }
  if (state.state === "failed") {
    return (
      <span className={s.pictureNote} role="status">
        Pictures not loaded: {pictureError(state.error)}
      </span>
    );
  }
  if (state.images.length === 0) {
    return <span className={s.pictureNote}>No pictures in this NZB.</span>;
  }
  const n = state.images.length;
  return (
    <>
      <span className={s.pictures} role="list" aria-label="Pictures">
        {state.images.map((p, i) => (
          <span key={p.id} role="listitem">
            <button
              type="button"
              className={s.thumb}
              onClick={() => setOpen(i)}
              aria-label={`Show picture ${i + 1} of ${n}`}
            >
              <img src={pictureUrl(p)} alt="" loading="lazy" decoding="async" />
            </button>
          </span>
        ))}
      </span>
      {open !== null && (
        <PictureDialog
          pictures={state.images}
          start={open}
          title={title}
          onClose={() => setOpen(null)}
        />
      )}
    </>
  );
}

/** Whether the pictures of a release can be asked for now: never asked, or failed. */
export const canLoad = (state: ReleaseImages | undefined) =>
  !state || state.state === "none" || state.state === "failed";

/** The chosen releases of the page and what can be done with them. */
export function ChooseBar({
  page,
  chosen,
  onChange,
  pictures,
}: {
  /** The page's releases that can be chosen. */
  page: { id: number; ask: Ask }[];
  chosen: ReadonlyMap<number, Ask>;
  onChange: (next: Map<number, Ask>) => void;
  pictures: Pictures;
}) {
  if (page.length === 0) return null;
  const onPage = page.filter((p) => chosen.has(p.id)).length;
  const all = onPage === page.length;
  const togglePage = () => {
    const next = new Map(chosen);
    for (const p of page) {
      if (all) next.delete(p.id);
      else next.set(p.id, p.ask);
    }
    onChange(next);
  };
  return (
    <div className={s.choose} role="group" aria-label="Chosen releases">
      <label className={ui.check}>
        <input
          type="checkbox"
          checked={all}
          ref={(el) => {
            if (el) el.indeterminate = onPage > 0 && !all;
          }}
          onChange={togglePage}
        />
        <span>Choose all on this page</span>
      </label>
      {chosen.size > 0 && (
        <>
          <span className={ui.hint}>
            {chosen.size === 1 ? "1 release" : `${chosen.size} releases`} chosen
          </span>
          <Button
            size="sm"
            variant="primary"
            busy={pictures.loading}
            onClick={() => {
              pictures.load([...chosen.values()]);
              onChange(new Map());
            }}
          >
            Load pictures
          </Button>
          <Button size="sm" variant="ghost" onClick={() => onChange(new Map())}>
            Clear choice
          </Button>
        </>
      )}
      <ErrorText error={pictures.error} />
    </div>
  );
}
