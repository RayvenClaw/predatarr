/**
 * `/watch/:id`: the page of one stream (docs/specs/streaming.md §12). It polls the session, runs
 * the codec check, offers to resume, and hands the playing part to the player.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { Link, useParams, useSearchParams } from "react-router";
import { api, unwrap } from "../../api/client";
import {
  buttonClass,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
} from "../../components/ui";
import { formatBytes } from "../../lib/format";
import { NZB_LIBRARY_KEY } from "../nzb-library/model";
import {
  acceptHigh10,
  audioName,
  browserSupports,
  checkPlayability,
  type Playability,
  type Ready,
  type Supported,
} from "./codec";
import { clock, loadPosition } from "./resume";
import { streamGone, streamKey, useStopOnLeave, useStream, type StreamInfo } from "./stream";
import s from "./Watch.module.css";

// The player (Video.js, hls.js, the skin's styles: about 250 kB gzipped) is its own chunk, not
// prefetched with the pages (web/scripts/prefetch-pages.ts) because few visitors watch. It is
// requested as soon as this page loads, so it arrives while the stream is being prepared.
const loadPlayer = () => import("./Player").then((m) => ({ default: m.Player }));
void loadPlayer();
const Player = lazy(loadPlayer);

const PHASES = [
  ["fetching_nzb", "Getting the release file from the indexer"],
  ["probing", "Looking at the files on Usenet"],
  ["checking", "Checking that the articles are there"],
  ["opening", "Reading the video"],
] as const;

/** Where the stream was started from: the library says so in the link it opens this page with. */
function useOrigin() {
  const [params] = useSearchParams();
  const library = params.get("from") === "library";
  return library
    ? { library, to: "/nzb-library", name: "library" }
    : { library, to: "/indexers/search", name: "search" };
}

function BackLink({ label }: { label?: string }) {
  const origin = useOrigin();
  return (
    <Link to={origin.to} className={buttonClass()}>
      {label ?? `Back to the ${origin.name}`}
    </Link>
  );
}

/** Not a link once saved: leaving this page stops the film. */
function SaveNzb({ info }: { info: StreamInfo }) {
  const queryClient = useQueryClient();
  const save = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/stream/{id}/save", { params: { path: { id: info.id } } })),
    onSuccess: (entry) => {
      queryClient.setQueryData<StreamInfo>(
        streamKey(info.id),
        (old) => old && { ...old, library_id: entry.id },
      );
      void queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
    },
  });
  if (info.library_id !== null && info.library_id !== undefined) {
    return <Chip tone="ok">Saved to the NZB library</Chip>;
  }
  if (!info.saveable) return null;
  return (
    <>
      {save.error && <ErrorText error={save.error} />}
      <Button busy={save.isPending} onClick={() => save.mutate()}>
        Save NZB
      </Button>
    </>
  );
}

function Preparing({ phase }: { phase: string }) {
  // A saved release needs nothing from the indexer.
  const steps = useOrigin().library ? PHASES.slice(1) : PHASES;
  const at = steps.findIndex(([p]) => p === phase);
  return (
    <Card>
      <ol className={s.phases} aria-label="Getting the stream ready">
        {steps.map(([p, text], i) => (
          <li
            key={p}
            aria-current={i === at ? "step" : undefined}
            data-state={i < at ? "done" : i === at ? "now" : "next"}
          >
            <span aria-hidden="true">{i < at ? "✓" : i === at ? "…" : "·"}</span> {text}
          </li>
        ))}
      </ol>
      <Loading label="Preparing the stream…" />
    </Card>
  );
}

function Banners({ info, ready }: { info: StreamInfo; ready: Ready }) {
  const live = info.ready ?? ready;
  const h = ready.health;
  const gaps = live.missing_articles + live.unavailable_articles;
  return (
    <div className={s.banners}>
      {h.verdict === "degraded" && (
        <p role="status" className={s.banner}>
          Some articles are missing from your providers ({h.missing} of {h.sampled} checked); expect
          short glitches.
        </p>
      )}
      {h.slow && (
        <p role="status" className={s.banner}>
          Your providers download at {h.mbps.toFixed(1)} MB/s but this film needs about{" "}
          {h.bitrate_mbps.toFixed(1)} MB/s; expect stalls.
        </p>
      )}
      {gaps > 0 && (
        <p role="status" className={s.banner}>
          So far {live.missing_articles} articles were missing and {live.unavailable_articles} could
          not be fetched ({formatBytes(live.gap_bytes)} skipped).
        </p>
      )}
    </div>
  );
}

function Playable({
  info,
  ready,
  supported,
}: {
  info: StreamInfo;
  ready: Ready;
  supported: Supported;
}) {
  const [play, setPlay] = useState<Playability | null>(null);
  // Set by "Try anyway": the name this browser accepts for a film it refused (§12.2).
  const [tryAs, setTryAs] = useState<string | null>(null);
  const checked = useMemo(
    () => (tryAs === null ? ready : { ...ready, video_codec: tryAs }),
    [ready, tryAs],
  );
  useEffect(() => (tryAs === null ? undefined : acceptHigh10()), [tryAs]);
  useEffect(() => {
    let stale = false;
    void checkPlayability(checked, supported).then((p) => {
      if (!stale) setPlay(p);
    });
    return () => {
      stale = true;
    };
  }, [checked, supported]);

  const saved = useMemo(() => loadPosition(ready.resume_key), [ready.resume_key]);
  // undefined: not asked yet; null: start over; number: resume there.
  const [choice, setChoice] = useState<number | null | undefined>(undefined);

  if (!play) return <Loading label="Checking what this browser can play…" />;
  if (play.kind === "video") {
    return (
      <Card>
        <h2>This browser cannot play this video</h2>
        <p>
          The film is {play.family.name} ({play.codec}). It is sent as it is, without converting it,
          and this browser has no decoder for it. {play.family.name} usually plays in{" "}
          {play.family.who}.
        </p>
        {play.tryAs !== null && (
          <p>
            This browser may still manage it: it refuses the format by name, and its decoder can
            often play it anyway. If the picture stays black, it cannot.
          </p>
        )}
        <div className={s.actions}>
          {play.tryAs !== null && (
            <Button variant="primary" onClick={() => setTryAs(play.tryAs)}>
              Try anyway
            </Button>
          )}
          <BackLink />
        </div>
      </Card>
    );
  }
  if (saved !== null && choice === undefined) {
    return (
      <Card>
        <h2>Continue where you stopped?</h2>
        <div className={s.actions}>
          <Button variant="primary" onClick={() => setChoice(saved)}>
            Resume at {clock(saved)}
          </Button>
          <Button onClick={() => setChoice(null)}>Start over</Button>
        </div>
      </Card>
    );
  }
  return (
    <>
      <Banners info={info} ready={ready} />
      {ready.video_converted && (
        <p role="status" className={s.banner}>
          This film is converted for your browser on the server. It uses CPU, so starting and
          seeking can take a moment.
        </p>
      )}
      {play.fellBackFrom && (
        <p role="status" className={s.banner}>
          This browser cannot play the {play.fellBackFrom} sound; another audio track was chosen.
          Change it in the Audio menu.
        </p>
      )}
      {play.audio === null && ready.audio.length > 0 && (
        <p role="status" className={s.banner}>
          No sound: this browser cannot decode {play.missing.join(", ")}.
        </p>
      )}
      <Suspense fallback={<Loading label="Loading the player…" />}>
        <Player
          id={info.id}
          ready={ready}
          initialAudio={play.audio}
          startAt={choice ?? 0}
          trying={tryAs !== null}
        />
      </Suspense>
      <p className={s.meta}>
        {ready.width}×{ready.height} · {ready.video_codec}
        {ready.audio[0] && ` · ${audioName(ready.audio[0].codec)}`} · measured{" "}
        {ready.health.mbps.toFixed(1)} MB/s
      </p>
    </>
  );
}

export function WatchPage({ supported = browserSupports }: { supported?: Supported }) {
  const { id = "" } = useParams();
  const q = useStream(id);
  useStopOnLeave(id);
  const origin = useOrigin();

  const info = q.data;
  const title = info?.ready?.release_name ?? "Watch";

  let body;
  if (streamGone(q.error)) {
    body = (
      <EmptyState title="This stream has ended" action={<BackLink />}>
        {`Streams stop after a few minutes without a viewer. Start it again from the ${origin.name}.`}
      </EmptyState>
    );
  } else if (q.error && !info) {
    body = (
      <ErrorState
        title="Could not reach the stream"
        error={q.error}
        onRetry={() => void q.refetch()}
      />
    );
  } else if (!info) {
    body = <Loading label="Opening the stream…" />;
  } else if (info.phase === "failed") {
    body = (
      <EmptyState title="This release cannot be streamed" action={<BackLink />}>
        {info.failure?.message ?? "It could not be prepared."}
      </EmptyState>
    );
  } else if (info.phase === "ready" && info.ready) {
    body = <Playable info={info} ready={info.ready} supported={supported} />;
  } else {
    body = <Preparing phase={info.phase} />;
  }

  return (
    <>
      <PageHeader
        title={title}
        documentTitle="Watch"
        actions={
          <>
            {info && <SaveNzb info={info} />}
            <BackLink label="Stop and go back" />
          </>
        }
      />
      {body}
    </>
  );
}
