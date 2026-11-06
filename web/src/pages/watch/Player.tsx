/**
 * The player (docs/specs/streaming.md §12.3): Video.js 10 with its packaged video skin and the
 * hls.js engine. The skin owns the controls, gestures and keys; what is ours (the audio menu, the
 * stall text, the saved position, the lock-screen title) lives in `PlayerExtras`, rendered inside
 * the skin so that it also shows in full screen.
 */
import { HlsJsVideo } from "@videojs/react/media/hlsjs-video";
import { VideoPlayer, VideoSkin } from "@videojs/react/video";
import "@videojs/react/video/skin.css";
import { useCallback, useEffect, useRef, useState } from "react";
import { baseUrl } from "../../api/client";
import type { Ready } from "./codec";
import { PlayerExtras, type Resume } from "./PlayerExtras";
import { loadChoice, OFF, saveChoice, type Choice } from "./shaders/catalogue";
import { ShaderLayer } from "./shaders/ShaderLayer";
import s from "./Watch.module.css";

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
  libraryId,
}: {
  id: string;
  libraryId?: number | null;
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
  const [shader, setShader] = useState<Choice>(() => loadChoice(ready.resume_key));
  const [shaderNote, setShaderNote] = useState<string | null>(null);
  const pickShader = (next: Choice) => {
    setShader(next);
    setShaderNote(null);
    saveChoice(ready.resume_key, next);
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
  const [plan, setPlan] = useState<Plan>({ audio: initialAudio, startAt, autoPlay: true });
  const query = plan.audio === null ? "" : `?audio=${plan.audio}`;
  const src = `${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}/master.m3u8${query}`;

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
        <VideoSkin className={s.skin}>
          <HlsJsVideo
            source={{
              src,
              engine: {
                // No worker: the CSP has no `worker-src blob:` (§9.4) and one stream is a light load.
                hlsJs: {
                  startPosition: plan.startAt > 0 ? plan.startAt : -1,
                  maxBufferLength: 60,
                  backBufferLength: 30,
                  enableWorker: false,
                  useMediaCapabilities: !trying,
                },
              },
            }}
            autoPlay={plan.autoPlay}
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
            libraryId={libraryId}
            shader={shader}
            onShader={pickShader}
            shaderNote={shaderNote}
          />
        </VideoSkin>
      </VideoPlayer>
    </div>
  );
}
