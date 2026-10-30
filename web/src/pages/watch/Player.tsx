/**
 * The player (docs/specs/streaming.md §12.3): a <video> fed by hls.js, with our own controls.
 * hls.js and the video element live in effects and handlers; render only reads state.
 */
import Hls from "hls.js";
import { useEffect, useId, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { baseUrl } from "../../api/client";
import { audioName, type Audio, type Ready } from "./codec";
import { clock, savePosition } from "./resume";
import s from "./Watch.module.css";

const SKIP = 10;
const SKIP_SMALL = 5;
const SAVE_EVERY = 5;
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];

type Mode = "hls" | "native" | "none";

function playbackMode(): Mode {
  if (Hls.isSupported()) return "hls";
  return document.createElement("video").canPlayType("application/vnd.apple.mpegurl")
    ? "native"
    : "none";
}

function bufferedEnd(v: HTMLVideoElement): number {
  const t = v.currentTime;
  for (let i = 0; i < v.buffered.length; i++) {
    if (v.buffered.start(i) <= t + 0.5 && v.buffered.end(i) >= t) return v.buffered.end(i);
  }
  return t;
}

function audioLabel(a: Audio): string {
  const lang = a.language && a.language !== "und" ? a.language.toUpperCase() : "Unknown language";
  const ch = a.channels === 1 ? "mono" : a.channels === 2 ? "stereo" : `${a.channels} channels`;
  return `${a.name || lang} · ${audioName(a.codec)} · ${ch}`;
}

function Menu({
  label,
  value,
  items,
  onPick,
}: {
  label: string;
  value: string;
  items: { key: string; text: string; checked: boolean }[];
  onPick: (key: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div className={s.menuWrap}>
      <button
        type="button"
        className={s.ctl}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={id}
        aria-label={label}
        onClick={() => setOpen((o) => !o)}
      >
        {value}
      </button>
      {open && (
        <div id={id} role="menu" aria-label={label} className={s.menu}>
          {items.map((it) => (
            <button
              key={it.key}
              type="button"
              role="menuitemradio"
              aria-checked={it.checked}
              className={s.menuItem}
              onClick={() => {
                onPick(it.key);
                setOpen(false);
              }}
            >
              {it.text}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Fatal hls.js errors in a row (no fragment loaded in between) before the player gives up. */
const MAX_RECOVERIES = 4;

export function Player({
  id,
  ready,
  initialAudio,
  startAt,
}: {
  id: string;
  ready: Ready;
  initialAudio: number | null;
  startAt: number;
}) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const hlsRef = useRef<Hls | null>(null);
  const startRef = useRef(startAt);
  const savedRef = useRef(0);
  const [mode] = useState(playbackMode);
  const [audio, setAudio] = useState<number | null>(initialAudio);
  const [sub, setSub] = useState(-1);
  const [speed, setSpeed] = useState(1);
  const [time, setTime] = useState(startAt);
  const [buffered, setBuffered] = useState(startAt);
  const [videoDuration, setVideoDuration] = useState(0);
  const [paused, setPaused] = useState(true);
  const [waiting, setWaiting] = useState(false);
  const [needsTap, setNeedsTap] = useState(false);
  const [broken, setBroken] = useState(false);
  const [volume, setVolume] = useState(1);
  const [muted, setMuted] = useState(false);
  const [full, setFull] = useState(false);
  const duration =
    Number.isFinite(videoDuration) && videoDuration > 0 ? videoDuration : ready.duration_ms / 1000;
  const sliderId = useId();
  // What a rebuilt pipeline (an audio switch) has to restore on the new element state.
  const keepRef = useRef({ speed: 1, sub: -1, paused: true });
  useEffect(() => {
    keepRef.current = { speed, sub, paused };
  }, [speed, sub, paused]);

  // The media pipeline: one hls.js per (stream, audio track).
  useEffect(() => {
    const video = videoRef.current;
    if (!video || mode === "none") return;
    const query = audio === null ? "" : `?audio=${audio}`;
    const url = `${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}/master.m3u8${query}`;
    const begin = startRef.current;
    const tryPlay = () => void video.play().catch(() => setNeedsTap(true));
    if (mode === "native") {
      const onMeta = () => {
        if (begin > 0) video.currentTime = begin;
        tryPlay();
      };
      video.addEventListener("loadedmetadata", onMeta, { once: true });
      video.src = url;
      return () => {
        video.removeEventListener("loadedmetadata", onMeta);
        video.removeAttribute("src");
        video.load();
      };
    }
    const hls = new Hls({
      startPosition: begin > 0 ? begin : -1,
      maxBufferLength: 60,
      backBufferLength: 30,
    });
    hlsRef.current = hls;
    let first = true;
    hls.on(Hls.Events.MANIFEST_PARSED, () => {
      const keep = keepRef.current;
      hls.subtitleTrack = keep.sub;
      hls.subtitleDisplay = keep.sub >= 0;
      video.playbackRate = keep.speed;
      // A paused video stays paused across an audio switch.
      if (first || !keep.paused) tryPlay();
      first = false;
    });
    // Recovery is bounded: a segment that keeps failing ends in the error screen, not a tight loop.
    let failures = 0;
    let retry: ReturnType<typeof setTimeout> | undefined;
    hls.on(Hls.Events.FRAG_LOADED, () => {
      failures = 0;
    });
    hls.on(Hls.Events.ERROR, (_e, data) => {
      if (!data.fatal) return;
      failures += 1;
      if (failures > MAX_RECOVERIES) {
        setBroken(true);
        return;
      }
      if (data.type === Hls.ErrorTypes.NETWORK_ERROR) {
        clearTimeout(retry);
        retry = setTimeout(() => hls.startLoad(), 1000 * failures);
      } else if (data.type === Hls.ErrorTypes.MEDIA_ERROR) hls.recoverMediaError();
      else setBroken(true);
    });
    hls.loadSource(url);
    hls.attachMedia(video);
    return () => {
      clearTimeout(retry);
      hls.destroy();
      hlsRef.current = null;
    };
  }, [id, audio, mode]);

  // The element's events into state.
  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    const on = (name: string, fn: () => void) => {
      v.addEventListener(name, fn);
      return () => v.removeEventListener(name, fn);
    };
    const update = () => {
      setTime(v.currentTime);
      setBuffered(bufferedEnd(v));
      if (Math.abs(v.currentTime - savedRef.current) >= SAVE_EVERY) {
        savedRef.current = v.currentTime;
        savePosition(ready.release_name, v.currentTime, duration, Date.now());
      }
    };
    const offs = [
      on("timeupdate", update),
      on("progress", update),
      on("durationchange", () => setVideoDuration(v.duration)),
      on("play", () => setPaused(false)),
      on("pause", () => setPaused(true)),
      on("playing", () => {
        setWaiting(false);
        setNeedsTap(false);
      }),
      on("waiting", () => setWaiting(true)),
      on("volumechange", () => {
        setVolume(v.volume);
        setMuted(v.muted);
      }),
    ];
    return () => offs.forEach((off) => off());
  }, [ready.release_name, duration]);

  useEffect(() => {
    const onFs = () => setFull(document.fullscreenElement === boxRef.current);
    document.addEventListener("fullscreenchange", onFs);
    return () => document.removeEventListener("fullscreenchange", onFs);
  }, []);

  const video = () => videoRef.current;
  const seekTo = (t: number) => {
    const v = video();
    if (v) v.currentTime = Math.min(Math.max(0, t), duration);
  };
  const toggle = () => {
    const v = video();
    if (!v) return;
    if (v.paused) void v.play().catch(() => setNeedsTap(true));
    else v.pause();
  };
  const setVol = (x: number) => {
    const v = video();
    if (!v) return;
    v.volume = Math.min(1, Math.max(0, x));
    if (x > 0) v.muted = false;
  };
  const toggleMute = () => {
    const v = video();
    if (v) v.muted = !v.muted;
  };
  const toggleFull = () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void boxRef.current?.requestFullscreen?.();
  };
  const togglePip = () => {
    const v = video();
    if (!v) return;
    if (document.pictureInPictureElement) void document.exitPictureInPicture();
    else void v.requestPictureInPicture?.();
  };
  const switchAudio = (key: string) => {
    const next = Number(key);
    if (next === audio) return;
    // The other playlist is loaded at the same place.
    startRef.current = video()?.currentTime ?? time;
    setAudio(next);
  };
  const switchSub = (key: string) => {
    const k = Number(key);
    setSub(k);
    const hls = hlsRef.current;
    if (hls) {
      hls.subtitleTrack = k;
      hls.subtitleDisplay = k >= 0;
    }
  };
  const changeSpeed = (key: string) => {
    const x = Number(key);
    setSpeed(x);
    const v = video();
    if (v) v.playbackRate = x;
  };

  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const t = e.target;
      if (t instanceof HTMLElement && /^(INPUT|SELECT|TEXTAREA)$/.test(t.tagName)) return;
      // A focused button handles space and enter itself.
      if (t instanceof HTMLButtonElement && (e.key === " " || e.key === "Enter")) return;
      const v = videoRef.current;
      if (!v) return;
      const at = v.currentTime;
      const done = () => e.preventDefault();
      switch (e.key) {
        case " ":
        case "k":
          done();
          if (v.paused) void v.play().catch(() => {});
          else v.pause();
          break;
        case "j":
          done();
          v.currentTime = Math.max(0, at - SKIP);
          break;
        case "l":
          done();
          v.currentTime = at + SKIP;
          break;
        case "ArrowLeft":
          done();
          v.currentTime = Math.max(0, at - SKIP_SMALL);
          break;
        case "ArrowRight":
          done();
          v.currentTime = at + SKIP_SMALL;
          break;
        case "ArrowUp":
          done();
          v.volume = Math.min(1, v.volume + 0.1);
          break;
        case "ArrowDown":
          done();
          v.volume = Math.max(0, v.volume - 0.1);
          break;
        case "m":
          done();
          v.muted = !v.muted;
          break;
        case "f":
          done();
          if (document.fullscreenElement) void document.exitFullscreen();
          else void boxRef.current?.requestFullscreen?.();
          break;
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  const pointerSeek = (e: PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    if (r.width <= 0) return;
    seekTo(((e.clientX - r.left) / r.width) * duration);
  };
  const sliderKeys = (e: KeyboardEvent<HTMLDivElement>) => {
    // Home and End belong to the slider alone; the arrows are handled for the whole page.
    if (e.key === "Home") seekTo(0);
    else if (e.key === "End") seekTo(duration);
    else return;
    e.preventDefault();
  };

  if (mode === "none" || broken) {
    return (
      <p role="alert" className={s.notice}>
        {broken
          ? "The video stopped because the stream could not be read. Go back and try another release."
          : "This browser cannot play streams. Try a current Chrome, Edge, Firefox or Safari."}
      </p>
    );
  }

  const pct = (x: number) =>
    `${Math.min(100, Math.max(0, duration > 0 ? (x / duration) * 100 : 0))}%`;
  const audioItems = ready.audio.map((a) => ({
    key: String(a.index),
    text: audioLabel(a),
    checked: a.index === audio,
  }));
  const subItems = [
    { key: "-1", text: "Off", checked: sub === -1 },
    ...ready.subtitles.map((x) => ({
      key: String(x.index),
      text: `${x.name || (x.language !== "und" ? x.language.toUpperCase() : `Track ${x.index + 1}`)}${x.forced ? " (forced)" : ""}`,
      checked: x.index === sub,
    })),
  ];

  return (
    <div ref={boxRef} className={s.player} data-fullscreen={full || undefined}>
      <div className={s.stage}>
        <video
          ref={videoRef}
          className={s.video}
          playsInline
          onClick={toggle}
          aria-label={ready.release_name}
        />
        {waiting && (
          <p role="status" className={s.waiting}>
            Waiting for Usenet…
          </p>
        )}
        {needsTap && paused && (
          <button type="button" className={s.bigPlay} onClick={toggle} aria-label="Play">
            ▶
          </button>
        )}
      </div>
      <div className={s.bar}>
        <div
          id={sliderId}
          role="slider"
          tabIndex={0}
          aria-label="Seek"
          aria-valuemin={0}
          aria-valuemax={Math.floor(duration)}
          aria-valuenow={Math.floor(time)}
          aria-valuetext={`${clock(time)} of ${clock(duration)}`}
          className={s.seek}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture?.(e.pointerId);
            pointerSeek(e);
          }}
          onPointerMove={(e) => e.buttons === 1 && pointerSeek(e)}
          onKeyDown={sliderKeys}
        >
          <span className={s.buffered} style={{ width: pct(buffered) }} />
          <span className={s.played} style={{ width: pct(time) }} />
        </div>
        <div className={s.row}>
          <button
            type="button"
            className={s.ctl}
            onClick={toggle}
            aria-label={paused ? "Play" : "Pause"}
          >
            {paused ? "▶" : "❚❚"}
          </button>
          <span className={s.time} aria-hidden="true">
            {clock(time)} / {clock(duration)}
          </span>
          <button
            type="button"
            className={s.ctl}
            onClick={toggleMute}
            aria-label={muted ? "Unmute" : "Mute"}
          >
            {muted || volume === 0 ? "🔇" : "🔊"}
          </button>
          <input
            type="range"
            className={s.volume}
            min={0}
            max={1}
            step={0.05}
            value={muted ? 0 : volume}
            aria-label="Volume"
            onChange={(e) => setVol(Number(e.target.value))}
          />
          <span className={s.spacer} />
          {ready.audio.length > 0 && (
            <Menu label="Audio track" value="Audio" items={audioItems} onPick={switchAudio} />
          )}
          {ready.subtitles.length > 0 && (
            <Menu label="Subtitles" value="Subtitles" items={subItems} onPick={switchSub} />
          )}
          <Menu
            label="Playback speed"
            value={`${speed}×`}
            items={SPEEDS.map((x) => ({ key: String(x), text: `${x}×`, checked: x === speed }))}
            onPick={changeSpeed}
          />
          {typeof document !== "undefined" && document.pictureInPictureEnabled && (
            <button
              type="button"
              className={s.ctl}
              onClick={togglePip}
              aria-label="Picture in picture"
            >
              ⧉
            </button>
          )}
          <button
            type="button"
            className={s.ctl}
            onClick={toggleFull}
            aria-label={full ? "Exit full screen" : "Full screen"}
          >
            ⛶
          </button>
        </div>
      </div>
    </div>
  );
}
