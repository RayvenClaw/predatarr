/**
 * The player (docs/specs/streaming.md §12.3): Video.js 10 with its packaged video skin and the
 * hls.js engine. The skin owns the controls, gestures and keys; what is ours (the audio menu, the
 * stall text, the saved position, the lock-screen title) lives in `PlayerExtras`, rendered inside
 * the skin so that it also shows in full screen.
 */
import { useQueryClient } from "@tanstack/react-query";
import { HlsJsVideo, type HlsJsAdapter } from "@videojs/react/media/hlsjs-video";
import { VideoPlayer, VideoSkin } from "@videojs/react/video";
import "@videojs/react/video/skin.css";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Ready } from "./codec";
import { PlayerExtras, type Resume } from "./PlayerExtras";
import { Recovery, usenetLoadPolicy, type Engine, type Status } from "./recovery";
import { useSeekPreviews } from "./SeekPreview";
import { loadChoice, OFF, saveChoice, type Choice } from "./shaders/catalogue";
import { ShaderLayer } from "./shaders/ShaderLayer";
import { mediaUrl, streamKey } from "./stream";
import s from "./Watch.module.css";

/** Made once: the engine options are compared by value, and a new object each render costs that. */
const LOAD_POLICY = usenetLoadPolicy();

/** Where the media comes from and where it starts: one value, so the two change together. */
type Plan = { audio: number | null; startAt: number; autoPlay: boolean };

export function Player({
  id,
  ready,
  playable,
  initialAudio,
  startAt,
  trying = false,
  onCanPlay,
  onVideo,
  onFrame,
  waitNote,
  fromDisk,
  libraryId,
  canMark,
}: {
  id: string;
  libraryId?: number | null;
  /** Moments can be saved (docs/specs/moments.md). */
  canMark?: boolean;
  ready: Ready;
  /** The audio tracks this browser can decode. */
  playable?: readonly number[];
  initialAudio: number | null;
  startAt: number;
  /** The film plays under another name ("Try anyway"): hls.js must not re-check the real one. */
  trying?: boolean;
  onCanPlay?: () => void;
  /** The element playing the film, for taking a frame of it. */
  onVideo?: (video: HTMLVideoElement | null) => void;
  /** The picture on screen can become a poster: the button for it shows while paused. */
  onFrame?: () => void;
  /** Why Usenet is not answering, while it is not. */
  waitNote?: string | null;
  /** Every article is read from this server, none from Usenet. */
  fromDisk?: boolean;
}) {
  const stage = useRef<HTMLDivElement>(null);
  const [video, setVideo] = useState<HTMLVideoElement | null>(null);
  useEffect(() => {
    const el = stage.current?.querySelector("video") ?? null;
    setVideo(el);
    onVideo?.(el);
    return () => onVideo?.(null);
  }, [onVideo]);
  // The picture shader (§41): off unless picked for this release; a failure turns it off and says why.
  const [shader, setShader] = useState<Choice>(() => loadChoice(ready.copy_key));
  const [shaderNote, setShaderNote] = useState<string | null>(null);
  const pickShader = (next: Choice) => {
    setShader(next);
    setShaderNote(null);
    saveChoice(ready.copy_key, next);
  };
  const shaderFailed = useCallback((reason: string) => {
    setShader(OFF);
    setShaderNote(`Shader off: ${reason}.`);
  }, []);
  useEffect(() => {
    if (!shaderNote) return;
    const t = setTimeout(() => setShaderNote(null), 10_000);
    return () => clearTimeout(t);
  }, [shaderNote]);
  // Errors are recovered from here (§12.8); the page shows "Reconnecting…" meanwhile.
  const queryClient = useQueryClient();
  const [status, setStatus] = useState<Status>("ok");
  const recovery = useRef<Recovery | null>(null);
  const checkSession = useCallback(
    () => void queryClient.invalidateQueries({ queryKey: streamKey(id) }),
    [queryClient, id],
  );
  const watched = useRef<{ adapter: HlsJsAdapter; follow: () => void } | null>(null);
  // The adapter makes a new hls.js engine for each source (an audio switch is one) and says so
  // with `loadstart`, before the engine loads anything: the recovery listens to it from there on,
  // so its error listener runs before Video.js's own.
  const onMedia = useCallback(
    (adapter: HlsJsAdapter | null) => {
      const before = watched.current;
      if (before?.adapter === adapter) return;
      before?.adapter.removeEventListener("loadstart", before.follow);
      watched.current = null;
      recovery.current ??= new Recovery(setStatus, checkSession);
      const r = recovery.current;
      // Gone (the player unmounts): no listener and no pending retry stays behind.
      if (!adapter) {
        r.watch(null);
        return;
      }
      const follow = () => r.watch(adapter.engine as unknown as Engine | null);
      follow();
      adapter.addEventListener("loadstart", follow);
      watched.current = { adapter, follow };
    },
    [checkSession],
  );
  // The picture over the seek bar (§44), where the release and the browser allow one.
  const thumbnail = useSeekPreviews(id, ready, video);
  const [plan, setPlan] = useState<Plan>({ audio: initialAudio, startAt, autoPlay: true });
  const src = mediaUrl(id, "master.m3u8", plan.audio);

  // The other audio playlist is loaded at the same place; whether to play, the speed and the
  // caption track are put back by PlayerExtras once the new source can play.
  // Before the first picture the element sits at 0, paused even with autoplay: nothing there to
  // carry over, so the switch keeps the plan it interrupts.
  const switchAudio = (audio: number, resume: Resume) =>
    setPlan((p) =>
      resume.time > 0 ? { audio, startAt: resume.time, autoPlay: !resume.paused } : { ...p, audio },
    );

  return (
    <div ref={stage} className={s.stage}>
      <VideoPlayer title={ready.release_name}>
        <VideoSkin className={s.skin} renderThumbnail={thumbnail}>
          <HlsJsVideo
            source={{
              src,
              engine: {
                // No worker: the CSP has no `worker-src blob:` (§9.4) and one stream is a light load.
                hlsJs: {
                  startPosition: plan.startAt > 0 ? plan.startAt : -1,
                  // The first segment is asked for while the browser still sets up its buffers.
                  startFragPrefetch: true,
                  maxBufferLength: 60,
                  backBufferLength: 30,
                  enableWorker: false,
                  useMediaCapabilities: !trying,
                  ...LOAD_POLICY,
                },
              },
            }}
            autoPlay={plan.autoPlay}
            mediaRef={onMedia}
            playsInline
            aria-label={ready.release_name}
          />
          {/* A new canvas per preset: the old one's WebGL context is released when it goes. */}
          {shader !== OFF && (
            <ShaderLayer key={shader} video={video} preset={shader} onFail={shaderFailed} />
          )}
          <PlayerExtras
            id={id}
            ready={ready}
            audio={plan.audio}
            playable={playable}
            onSwitchAudio={switchAudio}
            onCanPlay={onCanPlay}
            onFrame={onFrame}
            waitNote={waitNote}
            fromDisk={fromDisk}
            libraryId={libraryId}
            canMark={canMark}
            shader={shader}
            onShader={pickShader}
            shaderNote={shaderNote}
            recovery={status}
            video={video}
          />
        </VideoSkin>
      </VideoPlayer>
    </div>
  );
}
