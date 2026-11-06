/**
 * The shaded picture over the video (docs/specs/streaming.md §41): a canvas the size of the player
 * that redraws every frame the video shows, through the picked preset. The canvas covers the
 * browser's own subtitle drawing too, so the showing text track's cues are drawn here instead,
 * with the viewer's subtitle look. Anything that goes wrong turns the shader off with a reason.
 */
import { useEffect, useRef, useState } from "react";
import type { PresetId } from "./catalogue";
import type { Frame } from "./gl";
import s from "../Watch.module.css";

/** Largest drawing buffer: a 4K screen. More pixels than that only cost GPU time. */
const MAX_PIXELS = 3840 * 2160;

/** Where a `w`×`h` film sits, fitted and centred, in a `cw`×`ch` canvas. */
export function fit(w: number, h: number, cw: number, ch: number) {
  const scale = Math.min(cw / w, ch / h);
  const bw = w * scale;
  const bh = h * scale;
  return { x: (cw - bw) / 2, y: (ch - bh) / 2, w: bw, h: bh };
}

/** The canvas's drawing size for its size on the page: device pixels, at most `MAX_PIXELS`. */
export function bufferSize(cssW: number, cssH: number, dpr: number) {
  let w = Math.max(1, Math.round(cssW * dpr));
  let h = Math.max(1, Math.round(cssH * dpr));
  const over = Math.sqrt((w * h) / MAX_PIXELS);
  if (over > 1) {
    w = Math.max(1, Math.floor(w / over));
    h = Math.max(1, Math.floor(h / over));
  }
  return { w, h };
}

type VideoWithFrames = HTMLVideoElement & {
  requestVideoFrameCallback?: (cb: () => void) => number;
  cancelVideoFrameCallback?: (handle: number) => void;
};

export function ShaderLayer({
  video,
  preset,
  onFail,
}: {
  video: HTMLVideoElement | null;
  preset: PresetId;
  /** The shader stopped; `reason` is short and shown to the viewer. */
  onFail: (reason: string) => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [running, setRunning] = useState(false);
  const failRef = useRef(onFail);
  useEffect(() => {
    failRef.current = onFail;
  }, [onFail]);

  useEffect(() => {
    const el = canvas.current;
    const v = video as VideoWithFrames | null;
    if (!el || !v) return;
    let stopped = false;
    let frameHandle: number | null = null;
    let rafHandle: number | null = null;
    let observer: ResizeObserver | null = null;
    let renderer: { draw: (f: Frame) => void; dispose: () => void } | null = null;
    const fail = (e: unknown) => {
      if (stopped) return;
      stopped = true;
      // Our own reasons are shown; anything else (a failed download, a browser error) stays in the
      // console and the viewer gets a plain one.
      const ours = e instanceof Error && e.name === "ShaderError";
      if (!ours) console.warn("shader", e);
      const reason = ours ? e.message : "it could not start";
      failRef.current(reason);
    };
    const draw = () => {
      if (stopped || !renderer || v.readyState < 2 || v.videoWidth === 0) return;
      const size = bufferSize(el.clientWidth, el.clientHeight, window.devicePixelRatio || 1);
      if (el.width !== size.w) el.width = size.w;
      if (el.height !== size.h) el.height = size.h;
      try {
        renderer.draw({
          source: v,
          native: { w: v.videoWidth, h: v.videoHeight },
          box: fit(v.videoWidth, v.videoHeight, size.w, size.h),
        });
      } catch (e) {
        fail(e);
      }
    };
    // Every frame the video presents; where the browser cannot say when that is, every screen frame.
    const loop = () => {
      if (stopped) return;
      draw();
      if (v.requestVideoFrameCallback) frameHandle = v.requestVideoFrameCallback(loop);
      else rafHandle = requestAnimationFrame(loop);
    };
    // A paused film still needs a picture after a seek, a resize or a new source.
    const still = () => draw();
    import("./shaderEngine")
      .then(async (m) => {
        const passes = await m.loadPreset(preset);
        if (stopped) return;
        try {
          renderer = new m.Renderer(el, passes);
        } catch (e) {
          el.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
          throw e;
        }
        setRunning(true);
        // The browser's own subtitles would show through (Video.js lifts them above everything in
        // Chromium) or hide under the canvas: they are hidden and drawn by `Cues` instead.
        v.dataset.shaded = "";
        observer = new ResizeObserver(still);
        observer.observe(el);
        for (const ev of ["seeked", "loadeddata", "resize"]) v.addEventListener(ev, still);
        loop();
      })
      .catch(fail);
    return () => {
      stopped = true;
      setRunning(false);
      delete v.dataset.shaded;
      if (frameHandle !== null) v.cancelVideoFrameCallback?.(frameHandle);
      if (rafHandle !== null) cancelAnimationFrame(rafHandle);
      observer?.disconnect();
      for (const ev of ["seeked", "loadeddata", "resize"]) v.removeEventListener(ev, still);
      renderer?.dispose();
    };
  }, [video, preset]);

  return (
    <>
      <canvas ref={canvas} className={s.shaderCanvas} data-running={running} aria-hidden="true" />
      {running && video && <Cues video={video} />}
    </>
  );
}

const LOOK_VARS = ["--cue-size", "--cue-color", "--cue-bg"] as const;

type Shown = { cue: TextTrackCue; line: number | "auto" };

/** The cues the browser would draw, for the subtitle tracks showing. */
function Cues({ video }: { video: HTMLVideoElement }) {
  const [shown, setShown] = useState<Shown[]>([]);
  const [look, setLook] = useState<Record<string, string>>({});

  useEffect(() => {
    const tracks = video.textTracks as TextTrackList | undefined;
    if (!tracks) return;
    const bound = new Set<TextTrack>();
    const update = () => {
      const next: Shown[] = [];
      for (const t of Array.from(tracks)) {
        if (t.mode !== "showing" || (t.kind !== "subtitles" && t.kind !== "captions")) continue;
        for (const cue of Array.from(t.activeCues ?? [])) {
          const line = (cue as TextTrackCue & { line?: number | "auto" }).line;
          next.push({ cue, line: typeof line === "number" ? line : "auto" });
        }
      }
      setShown(next);
    };
    const bind = () => {
      for (const t of Array.from(tracks)) {
        if (bound.has(t)) continue;
        bound.add(t);
        t.addEventListener("cuechange", update);
      }
      update();
    };
    bind();
    tracks.addEventListener("addtrack", bind);
    tracks.addEventListener("removetrack", update);
    tracks.addEventListener("change", update);
    return () => {
      tracks.removeEventListener("addtrack", bind);
      tracks.removeEventListener("removetrack", update);
      tracks.removeEventListener("change", update);
      for (const t of bound) t.removeEventListener("cuechange", update);
    };
  }, [video]);

  // The viewer's look sits on the video (subtitleTuning.ts); it is copied over when it changes.
  useEffect(() => {
    const read = () =>
      setLook(Object.fromEntries(LOOK_VARS.map((k) => [k, video.style.getPropertyValue(k)])));
    read();
    const observer = new MutationObserver(read);
    observer.observe(video, { attributes: true, attributeFilter: ["style"] });
    return () => observer.disconnect();
  }, [video]);

  if (shown.length === 0) return null;
  // Lifted cues (a negative line, as the subtitle tuner sets) sit that many lines higher.
  const lift = Math.max(
    0,
    ...shown.map((c) => (typeof c.line === "number" && c.line < 0 ? -c.line - 1 : 0)),
  );
  const top = shown.filter((c) => typeof c.line === "number" && c.line >= 0);
  const bottom = shown.filter((c) => !(typeof c.line === "number" && c.line >= 0));
  const style = Object.fromEntries(Object.entries(look).filter(([, v]) => v !== ""));
  return (
    <div className={s.shaderCues} style={style}>
      <div>
        {top.map((c, i) => (
          <CueText key={i} cue={c.cue} />
        ))}
      </div>
      <div style={{ marginBottom: `${lift * 1.4}em` }}>
        {bottom.map((c, i) => (
          <CueText key={i} cue={c.cue} />
        ))}
      </div>
    </div>
  );
}

/** A cue's text with its WebVTT italics and bold, built by the browser (no HTML is parsed). */
function CueText({ cue }: { cue: TextTrackCue }) {
  const el = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const span = el.current;
    if (!span) return;
    const vtt = cue as TextTrackCue & { getCueAsHTML?: () => DocumentFragment; text?: string };
    if (typeof vtt.getCueAsHTML === "function") span.replaceChildren(vtt.getCueAsHTML());
    else span.textContent = vtt.text ?? "";
  }, [cue]);
  return <span ref={el} className={s.shaderCue} />;
}
