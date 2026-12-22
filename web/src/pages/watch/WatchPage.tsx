/**
 * `/watch/:id`: the page of one stream (docs/specs/streaming.md §12). It polls the session, runs
 * the codec check, offers to resume, and hands the playing part to the player.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  createElement,
  useEffect,
  useMemo,
  useState,
  type ComponentProps,
  type MouseEvent,
} from "react";
import { Link, useLocation, useNavigate, useParams, useSearchParams } from "react-router";
import { api, baseUrl, unwrap } from "../../api/client";
import { useIsViewer } from "../../app/viewer";
import {
  Alert,
  buttonClass,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  PageHeader,
  ui,
} from "../../components/ui";
import { formatBytes } from "../../lib/format";
import { setPoster } from "../nzb-library/image";
import { libraryPlace, NZB_LIBRARY_KEY } from "../nzb-library/model";
import { PosterThumb } from "../nzb-library/Poster";
import {
  acceptHigh10,
  browserSupports,
  checkPlayability,
  type Playability,
  type Ready,
  type Supported,
} from "./codec";
import { FileBrowser } from "./Files";
import { LangSettings } from "./LangSettings";
import { loadPrefs, preferredAudio } from "./langPrefs";
import { useMomentJump } from "./moments";
import { NextUp } from "./NextUp";
import { loadOrigin, movedOn, saveOrigin, type Origin } from "./origin";
import { SubtitleTuner } from "./SubtitleTuner";
import { loadDelay, loadLook, saveDelay, saveLook, useSubtitleTuning } from "./subtitleTuning";
import { carryOn, grabFrame, hold, showsFrame, type Frame } from "./frame";
import { clock, fetchShared, loadPosition } from "./resume";
import { fromDisk, waitNote, type Browser } from "./steps";
import { fetchPlayer, keepStarted } from "./start";

import { StreamDetails, StreamSteps } from "./StreamSteps";
import {
  streamGone,
  streamKey,
  usePlayerCode,
  usePreloaded,
  useStopOnLeave,
  useStream,
  type PlayerType,
  type StreamInfo,
} from "./stream";
import s from "./Watch.module.css";

// Requested as soon as this page loads, so it arrives while the stream is being prepared.
fetchPlayer();

/** Where the stream was started from: the library says so in the link it opens this page with. */
function useOrigin() {
  const [params] = useSearchParams();
  const { pathname } = useLocation();
  const library = params.get("from") === "library" || pathname.startsWith("/watch/library/");
  if (params.get("from") === "moments") return { library: true, to: "/moments", name: "moments" };
  return library
    ? { library, to: libraryPlace(params.get("back")), name: "NZB library" }
    : { library, to: "/indexers/search", name: "search" };
}

function BackLink({ label, onClick }: { label?: string; onClick?: (e: MouseEvent) => void }) {
  const origin = useOrigin();
  return (
    <Link to={origin.to} className={buttonClass()} onClick={onClick}>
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
    return (
      <>
        <Chip tone="ok">Saved to the NZB library</Chip>
        {info.library_poster && <Chip tone="ok">Has a poster</Chip>}
      </>
    );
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

/** Back to the list of the release's files, from a film that plays or one that did not. */
function BrowseFiles({ info }: { info: StreamInfo }) {
  const queryClient = useQueryClient();
  const browse = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/stream/{id}/browse", { params: { path: { id: info.id } } })),
    onSuccess: (next) => queryClient.setQueryData<StreamInfo>(streamKey(info.id), next),
  });
  if (!info.browsable || (info.phase !== "ready" && info.phase !== "failed")) return null;
  return (
    <>
      {browse.error && <ErrorText error={browse.error} />}
      <Button busy={browse.isPending} onClick={() => browse.mutate()}>
        Browse files
      </Button>
    </>
  );
}

/** A frame on its way to being a poster, and what taking it interrupted. */
type Taken = Frame & { stopping: boolean; wasPlaying: boolean };

/**
 * Asks whether this frame becomes the poster, showing it as the list will. A release not in the
 * library yet is saved with it: a poster needs an entry to belong to.
 */
function FrameDialog({
  info,
  frame,
  onDone,
  onKeep,
  onStop,
}: {
  info: StreamInfo;
  frame: Taken;
  onDone: () => void;
  onKeep: () => void;
  onStop: () => void;
}) {
  const queryClient = useQueryClient();
  const saved = info.library_id ?? null;
  const use = useMutation({
    mutationFn: async () => {
      const params = { params: { path: { id: info.id } } };
      const id = saved ?? (await unwrap(api.POST("/api/v1/stream/{id}/save", params))).id;
      await setPoster(id, frame.blob);
      return id;
    },
    onSuccess: (id) => {
      queryClient.setQueryData<StreamInfo>(
        streamKey(info.id),
        (old) => old && { ...old, library_id: id, library_poster: true },
      );
      void queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
      onDone();
    },
  });
  const what =
    saved === null
      ? "The NZB is saved to the library along with it."
      : info.library_poster
        ? "It replaces the poster this release has."
        : "The NZB library shows it beside this release.";
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onKeep()}
      title="Use this frame as the poster?"
      description={what}
      busy={use.isPending}
      footer={
        <>
          <Button disabled={use.isPending} onClick={onKeep}>
            {frame.stopping ? "Keep watching" : "Cancel"}
          </Button>
          {frame.stopping && (
            <Button disabled={use.isPending} onClick={onStop}>
              Stop without poster
            </Button>
          )}
          <Button variant="primary" busy={use.isPending} onClick={() => use.mutate()}>
            {frame.stopping ? "Use as poster and stop" : "Use as poster"}
          </Button>
        </>
      }
    >
      <div className={s.framePreview}>
        <img className={s.frameImage} src={frame.url} alt="The frame on screen" />
        <figure className={s.frameList}>
          <PosterThumb src={frame.url} />
          <figcaption>In the list</figcaption>
        </figure>
      </div>
      {use.error && <ErrorText error={use.error} />}
    </Modal>
  );
}

/** The file behind the film, also for a browser that cannot play it. The browser runs the download,
 * so it goes on when this page is left. */
function DownloadVideo({ info }: { info: StreamInfo }) {
  if (info.phase !== "ready") return null;
  return (
    <a
      className={buttonClass()}
      href={`${baseUrl()}/api/v1/stream/${encodeURIComponent(info.id)}/download`}
      download
    >
      Download video
    </a>
  );
}

const NO_BROWSER = { checked: false, canPlay: false };

function Preparing({ info }: { info: StreamInfo }) {
  const { library } = useOrigin();
  return (
    <>
      <Card>
        <StreamSteps info={info} library={library} browser={NO_BROWSER} />
        <Loading label="Preparing the stream…" inline />
      </Card>
      <StreamDetails info={info} />
    </>
  );
}

/** The server takes no longer one (MAX_PASSWORD_BYTES). */
const PASSWORD_MAX = 256;

/** An encrypted release the indexer had no key for: its owner may know the password. */
function PasswordForm({ info }: { info: StreamInfo }) {
  const queryClient = useQueryClient();
  const [password, setPassword] = useState("");
  const unlock = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/stream/{id}/password", {
          params: { path: { id: info.id } },
          body: { password },
        }),
      ),
    onSuccess: (next) => {
      setPassword("");
      queryClient.setQueryData<StreamInfo>(streamKey(info.id), next);
    },
  });
  if (!info.unlockable) return null;
  return (
    <Card>
      <form
        className={s.password}
        onSubmit={(e) => {
          e.preventDefault();
          if (password.trim()) unlock.mutate();
        }}
      >
        <Field
          label="Password"
          hint="It is not logged. Once it opens the release, it is kept with the release in the NZB library, if you save it there."
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="password"
              autoComplete="off"
              maxLength={PASSWORD_MAX}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          )}
        </Field>
        <div className={ui.actions}>
          <Button
            type="submit"
            variant="primary"
            busy={unlock.isPending}
            disabled={!password.trim()}
          >
            Open the release
          </Button>
        </div>
        <ErrorText error={unlock.error} />
      </form>
    </Card>
  );
}

/**
 * "Try another copy" (§42): the next release of the same film or episode in the search this stream
 * came from, checked for completeness on the server, replaces this one.
 */
function AnotherCopy({ info }: { info: StreamInfo }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const from = useMemo(() => loadOrigin(info.id), [info.id]);
  const another = useMutation({
    mutationFn: (o: Origin) =>
      unwrap(
        api.POST("/api/v1/stream/{id}/another", {
          params: { path: { id: info.id } },
          body: { search: o.search, row: o.row, tried: o.tried },
        }),
      ),
    onSuccess: (out, o) => {
      saveOrigin(out.stream.id, movedOn(o, out.row));
      queryClient.setQueryData(streamKey(out.stream.id), out.stream);
      void navigate(`/watch/${encodeURIComponent(out.stream.id)}`, { replace: true });
    },
  });
  if (!from) return null;
  return (
    <>
      <Button variant="primary" busy={another.isPending} onClick={() => another.mutate(from)}>
        Try another copy
      </Button>
      {another.isPending && (
        <p role="status" className={s.meta}>
          Looking for another release of it and checking that your providers have it…
        </p>
      )}
      {another.error && <ErrorText error={another.error} />}
    </>
  );
}

/** Why it failed, and the step it stopped in. The way back stays above the list. */
function Failed({ info }: { info: StreamInfo }) {
  const { library } = useOrigin();
  return (
    <>
      <EmptyState
        title="This release cannot be streamed"
        action={
          <div className={s.actions}>
            {!library && <AnotherCopy info={info} />}
            <BackLink />
          </div>
        }
      >
        {info.failure?.message ?? "It could not be prepared."}
      </EmptyState>
      <PasswordForm info={info} />
      <Card>
        <StreamSteps info={info} library={library} browser={NO_BROWSER} />
        {info.failure && <p className={s.meta}>Error code: {info.failure.code}</p>}
      </Card>
      <StreamDetails info={info} />
    </>
  );
}

/** Below the player: the steps fold away once the film can play. */
function Below({ info, browser }: { info: StreamInfo; browser: Browser }) {
  const { library } = useOrigin();
  const steps = <StreamSteps info={info} library={library} browser={browser} />;
  return (
    <>
      {browser.canPlay ? (
        <details className={s.panel}>
          <summary>How the stream started</summary>
          {steps}
        </details>
      ) : (
        <Card>{steps}</Card>
      )}
      {browser.canPlay && info.ready && <LangSettings ready={info.ready} />}
      <StreamDetails info={info} />
    </>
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
      {h.slow && !fromDisk(info.progress) && (
        <p role="status" className={s.banner}>
          Your providers download at {h.mbps.toFixed(1)} MB/s but this video needs about{" "}
          {h.bitrate_mbps.toFixed(1)} MB/s; expect stalls.
        </p>
      )}
      {live.silent_audio_frames > 0 && (
        <p role="status" className={s.banner}>
          Part of this sound uses a coding this server cannot decode yet, so some stretches are
          silent. Another release of it may play fully.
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

/** The player, or a word about its code while that is still on its way. */
function LoadedPlayer(props: ComponentProps<PlayerType>) {
  const code = usePlayerCode();
  return code ? createElement(code, props) : <Loading label="Loading the player…" />;
}

function Playable({
  info,
  ready,
  supported,
  canPlay,
  onCanPlay,
  onVideo,
  onFrame,
  video,
  jumpTo,
}: {
  info: StreamInfo;
  ready: Ready;
  supported: Supported;
  canPlay: boolean;
  /** A moment to start at, in seconds; there is nothing to ask then. */
  jumpTo: number | null;
  video: HTMLVideoElement | null;
  onCanPlay: () => void;
  onVideo: (video: HTMLVideoElement | null) => void;
  onFrame: () => void;
}) {
  const viewer = useIsViewer();
  const [play, setPlay] = useState<Playability | null>(null);
  const prefs = useMemo(() => loadPrefs(), []);
  // Subtitle timing belongs to the release (another release of the film has its own timing).
  const [delay, setDelay] = useState(() => loadDelay(ready.copy_key));
  const [look, setLook] = useState(loadLook);
  useSubtitleTuning(video, delay, look);
  // A file added on the page (§38) is shifted by the tuner too, also for a film without subtitles.
  const [ownTracks, setOwnTracks] = useState(false);
  useEffect(() => {
    const list = video?.textTracks;
    if (!list || typeof list.addEventListener !== "function") return;
    const look = () =>
      setOwnTracks(Array.from(list).some((t) => t.kind === "subtitles" || t.kind === "captions"));
    look();
    list.addEventListener("addtrack", look);
    return () => list.removeEventListener("addtrack", look);
  }, [video]);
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

  // Asked once per film: a later answer must not bring the question back over a playing film.
  const shared = useQuery({
    queryKey: ["position", ready.resume_key],
    queryFn: () => fetchShared(ready.resume_key),
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
  });
  // The place is kept per film or episode (§43). One this browser kept under the release, before
  // that, still counts while the server knows nothing newer.
  const saved = useMemo(() => {
    const here = loadPosition(ready.resume_key, shared.data);
    if (here !== null || ready.copy_key === ready.resume_key) return here;
    return shared.data && shared.data.updated_at > 0 ? null : loadPosition(ready.copy_key);
  }, [ready.resume_key, ready.copy_key, shared.data]);
  // undefined: not asked yet; null: start over; number: resume there.
  const [choice, setChoice] = useState<number | null | undefined>(jumpTo ?? undefined);

  const chosen =
    play?.kind === "video" || !play
      ? undefined
      : (preferredAudio(play.tracks, (a) => play.playable.includes(a.index), prefs)?.index ??
        play.audio);
  const asking = shared.isPending || (saved !== null && choice === undefined);
  usePreloaded(info.id, chosen, asking ? undefined : (choice ?? 0));

  const below = <Below info={info} browser={{ checked: play !== null, canPlay }} />;
  if (!play || shared.isPending) {
    return (
      <>
        <Loading label="Checking what this browser can play…" />
        {below}
      </>
    );
  }
  if (play.kind === "video") {
    return (
      <>
        <Card>
          <h2>This browser cannot play this video</h2>
          <p>
            The video is {play.family.name} ({play.codec}). It is sent as it is, without converting
            it, and this browser has no decoder for it. {play.family.name} usually plays in{" "}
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
        {below}
      </>
    );
  }
  if (saved !== null && choice === undefined) {
    return (
      <>
        <Card>
          <h2>Continue where you stopped?</h2>
          <div className={s.actions}>
            <Button variant="primary" onClick={() => setChoice(saved)}>
              Resume at {clock(saved)}
            </Button>
            <Button onClick={() => setChoice(null)}>Start over</Button>
          </div>
        </Card>
        {below}
      </>
    );
  }
  return (
    <>
      <Banners info={info} ready={ready} />
      {ready.video_converted && (
        <p role="status" className={s.banner}>
          This video is converted for your browser on the server. It uses CPU, so starting and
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
      <LoadedPlayer
        id={info.id}
        ready={{ ...ready, audio: play.tracks }}
        playable={play.playable}
        initialAudio={chosen ?? null}
        startAt={choice ?? 0}
        trying={tryAs !== null}
        onCanPlay={onCanPlay}
        onVideo={onVideo}
        onFrame={!viewer && (info.saveable || info.library_id != null) ? onFrame : undefined}
        waitNote={waitNote(info)}
        fromDisk={fromDisk(info.progress)}
        libraryId={info.library_id}
        canMark={info.library_id != null || (!viewer && info.saveable)}
      />
      <NextUp info={info} video={video} />
      {(ready.subtitles.length > 0 || ownTracks) && (
        <SubtitleTuner
          delay={delay}
          look={look}
          onDelay={(seconds) => {
            setDelay(seconds);
            saveDelay(ready.copy_key, seconds);
          }}
          onLook={(next) => {
            setLook(next);
            saveLook(next);
          }}
        />
      )}
      {below}
    </>
  );
}

export function WatchPage({
  supported = browserSupports,
  streamId,
}: {
  supported?: Supported;
  /** Set by the library's address, which starts the stream itself; otherwise the address names it. */
  streamId?: string;
}) {
  const { id: named = "" } = useParams();
  const id = streamId ?? named;
  // The stream whose film could play: another id starts over.
  const [playing, setPlaying] = useState<string | null>(null);
  const canPlay = playing === id;
  const q = useStream(id, canPlay);
  useStopOnLeave(id);
  const origin = useOrigin();
  const viewer = useIsViewer();
  const navigate = useNavigate();
  const [video, setVideo] = useState<HTMLVideoElement | null>(null);
  const [taken, setTaken] = useState<Taken | null>(null);
  const [frameError, setFrameError] = useState<unknown>(null);

  const info = q.data;
  const jump = useMomentJump(info);
  const leave = () => void navigate(origin.to);
  const take = async (stopping: boolean) => {
    if (!video) return;
    setFrameError(null);
    const wasPlaying = hold(video);
    try {
      setTaken({ ...(await grabFrame(video)), stopping, wasPlaying });
    } catch (e) {
      if (stopping) return leave();
      if (wasPlaying) carryOn(video);
      setFrameError(e);
    }
  };
  // Stopping an entry that has no poster yet is the moment to give it one. An entry with a poster,
  // or a release not saved, leaves at once: trying out releases must not ask each time.
  const onStop = (e: MouseEvent) => {
    if (viewer || !video || info?.library_id == null) return;
    if (info.library_poster || !showsFrame(video)) return;
    e.preventDefault();
    void take(true);
  };
  const keep = () => {
    if (video && taken?.wasPlaying) carryOn(video);
    setTaken(null);
  };
  const title = info?.ready?.release_name ?? info?.file_name ?? "Watch";
  // Back at the list (or on a new video): the next film starts its first picture over.
  const phase = info?.phase;
  const [lastPhase, setLastPhase] = useState(phase);
  if (phase !== lastPhase) {
    setLastPhase(phase);
    if (phase !== "ready") setPlaying(null);
  }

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
    body = <Failed info={info} />;
  } else if (jump.waiting) {
    body = <Preparing info={info} />;
  } else if (info.phase === "browse") {
    body = <FileBrowser info={info} />;
  } else if (info.phase === "ready" && info.ready) {
    body = (
      <Playable
        info={info}
        ready={info.ready}
        supported={supported}
        canPlay={canPlay}
        jumpTo={jump.at}
        onCanPlay={() => {
          if (canPlay) return;
          setPlaying(id);
          // The next regular answer is seconds away; the first segment's numbers are there now.
          void q.refetch();
        }}
        onVideo={setVideo}
        video={video}
        onFrame={() => void take(false)}
      />
    );
  } else {
    body = <Preparing info={info} />;
  }

  return (
    <>
      <PageHeader
        title={title}
        documentTitle="Watch"
        actions={
          <>
            {info && <BrowseFiles info={info} />}
            {info && !viewer && <DownloadVideo info={info} />}
            {info && !viewer && <SaveNzb info={info} />}
            <BackLink label="Stop and go back" onClick={onStop} />
          </>
        }
      />
      {info?.download_stopped && (
        <Alert role="alert">
          <strong>The download stopped</strong>
          <span>
            Your providers could not deliver part of this video, so the file is incomplete. Save the
            NZB to fetch it with a downloader that can repair it.
          </span>
        </Alert>
      )}
      {jump.lost && <Alert>That moment is gone, or its video is no longer in this release.</Alert>}
      {frameError != null && <ErrorText error={frameError} />}
      {body}
      {info && taken && (
        <FrameDialog
          info={info}
          frame={taken}
          onDone={() => (taken.stopping ? leave() : setTaken(null))}
          onKeep={keep}
          onStop={leave}
        />
      )}
    </>
  );
}

/**
 * `/watch/library/:entry`: an address that starts (or joins) the stream of a library entry, so a
 * bookmark, a reload or an installed app's shortcut works (spec streaming.md §29).
 */
export function LibraryWatchPage({ supported }: { supported?: Supported }) {
  const { entry = "" } = useParams();
  const origin = useOrigin();
  const queryClient = useQueryClient();
  const number = /^[0-9]{1,15}$/.test(entry) ? Number(entry) : 0;
  const start = useQuery({
    queryKey: ["library-start", number],
    queryFn: async () => {
      const path = { params: { path: { id: number } } };
      const stream = await unwrap(api.POST("/api/v1/nzb-library/{id}/stream", path));
      keepStarted(queryClient, stream);
      return stream;
    },
    enabled: number > 0,
    // A start is an action, not data: once per visit, never again by itself, never kept.
    staleTime: Infinity,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  if (start.data) return <WatchPage supported={supported} streamId={start.data.id} />;
  if (number === 0 || start.error) {
    return (
      <>
        <PageHeader title="Watch" />
        <ErrorState
          title="Could not start this entry"
          error={start.error ?? new Error("not an entry")}
          onRetry={number > 0 ? () => void start.refetch() : undefined}
        />
        <div className={s.actions}>
          <BackLink />
        </div>
      </>
    );
  }
  return (
    <>
      <PageHeader title="Watch" documentTitle="Watch" />
      <Loading label={`Starting from the ${origin.name}…`} />
    </>
  );
}
