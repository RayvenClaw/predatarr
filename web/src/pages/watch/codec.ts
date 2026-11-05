/**
 * Whether this browser can decode a stream (docs/specs/streaming.md §12.2). A video codec the
 * browser lacks is explained, not worked around; AC-3 sound comes in a second form the server
 * converts (§21), and the check picks the form this browser plays.
 */
import type { Schemas } from "../../api/client";

export type Ready = Schemas["StreamReady"];
export type Audio = Schemas["StreamAudio"];

/** Answers "can this browser decode `video/mp4; codecs=…`?". */
export type Supported = (
  type: string,
  video?: { width: number; height: number; mbps: number },
) => Promise<boolean>;

export interface VideoFamily {
  name: string;
  /** Who can usually play it. */
  who: string;
}

/** H.264 profiles outside Baseline, Main and High, by the byte after `avc1.`. */
const RARE_H264: Record<string, string> = {
  "6e": "10-bit H.264 (High 10 profile)",
  "7a": "H.264 in the High 4:2:2 profile",
  f4: "H.264 in the High 4:4:4 profile",
};

export function videoFamily(codec: string): VideoFamily {
  const c = codec.toLowerCase();
  if (c.startsWith("avc1") || c.startsWith("avc3")) {
    const rare = RARE_H264[c.slice(5, 7)];
    if (rare) {
      return {
        name: rare,
        who: "Chrome or Edge on a computer; Firefox refuses it, and an ordinary 8-bit release of the same video plays in every current browser",
      };
    }
    return { name: "H.264", who: "every current browser" };
  }
  if (c.startsWith("hvc1") || c.startsWith("hev1")) {
    return {
      name: "HEVC (H.265)",
      who: "Safari, and Chrome or Edge on a computer whose graphics hardware decodes HEVC",
    };
  }
  if (c.startsWith("av01")) {
    return {
      name: "AV1",
      who: "current Chrome, Edge and Firefox (Safari only on recent Apple hardware)",
    };
  }
  if (c.startsWith("vp09")) {
    return {
      name: "VP9",
      who: "current Chrome, Edge and Firefox (Safari only on recent Apple hardware)",
    };
  }
  return { name: codec, who: "browsers that support this codec" };
}

/** A readable name for an audio codec string. */
export function audioName(codec: string): string {
  const c = codec.toLowerCase();
  if (c.startsWith("mp4a.40")) return "AAC";
  // MPEG-1 (0x6B) and MPEG-2 (0x69) audio; layer II is refused before it gets here.
  if (c.startsWith("mp4a.6b") || c.startsWith("mp4a.69")) return "MP3";
  if (c === "opus") return "Opus";
  if (c === "flac") return "FLAC";
  if (c === "ac-3") return "Dolby Digital (AC-3)";
  if (c === "ec-3") return "Dolby Digital Plus (E-AC-3)";
  if (c === "dtsl") return "DTS-HD Master Audio";
  if (c.startsWith("dts")) return "DTS";
  return codec;
}

/** One audio track as the menu and the details list it. */
export function audioLabel(a: Audio): string {
  const lang = a.language && a.language !== "und" ? a.language.toUpperCase() : "Unknown language";
  const ch = a.channels === 1 ? "mono" : a.channels === 2 ? "stereo" : `${a.channels} channels`;
  const codec = a.converted_from == null ? audioName(a.codec) : "Converted on the server";
  return `${a.name || lang} · ${codec} · ${ch}`;
}

export type Playability =
  | {
      kind: "video";
      family: VideoFamily;
      codec: string;
      /** The same film named so that this browser accepts it (`asHigh`), when it does. */
      tryAs: string | null;
    }
  | {
      kind: "ok";
      /** The audio track to start with; null for a film without sound or none this browser plays. */
      audio: number | null;
      /** The default track could not be played and this one was chosen instead. */
      fellBackFrom: string | null;
      /** Audio codecs the browser cannot decode (all of them when `audio` is null). */
      missing: string[];
      /** One entry per sound of the film: the form of each that this browser plays. */
      tracks: Audio[];
      /** The indexes of `tracks` this browser can decode. */
      playable: number[];
    };

const type = (video: string, audio?: string) =>
  `video/mp4; codecs="${audio ? `${video},${audio}` : video}"`;

const HIGH_10 = /\b(avc[13]\.)6e/gi;

/** A High 10 codec string named as High, or null for anything else. */
export function asHigh(codec: string): string | null {
  const high = codec.replace(HIGH_10, "$164");
  return high === codec ? null : high;
}

/**
 * Firefox refuses High 10 by its name and then decodes it correctly when it is called High (spec
 * §12.2). The name comes from the init segment too, so hls.js cannot be told another one: until the
 * returned function runs, the name is changed where it reaches the browser.
 */
export function acceptHigh10(): () => void {
  if (typeof MediaSource === "undefined") return () => undefined;
  const { isTypeSupported } = MediaSource;
  const { addSourceBuffer } = MediaSource.prototype;
  const renamed = (t: string) => asHigh(t) ?? t;
  MediaSource.isTypeSupported = (t) => isTypeSupported.call(MediaSource, renamed(t));
  MediaSource.prototype.addSourceBuffer = function (t) {
    return addSourceBuffer.call(this, renamed(t));
  };
  return () => {
    MediaSource.isTypeSupported = isTypeSupported;
    MediaSource.prototype.addSourceBuffer = addSourceBuffer;
  };
}

export async function checkPlayability(ready: Ready, supported: Supported): Promise<Playability> {
  const dims = { width: ready.width, height: ready.height, mbps: ready.health.bitrate_mbps * 8 };
  if (!(await supported(type(ready.video_codec), dims))) {
    const high = asHigh(ready.video_codec);
    return {
      kind: "video",
      family: videoFamily(ready.video_codec),
      codec: ready.video_codec,
      tryAs: high !== null && (await supported(type(high), dims)) ? high : null,
    };
  }
  const plays = new Map<number, boolean>();
  for (const a of ready.audio) {
    plays.set(a.index, await supported(type(ready.video_codec, a.codec)));
  }
  // A track the browser plays stands for itself; otherwise its converted copy stands for it.
  const tracks = ready.audio.flatMap((a) => {
    if (a.converted_from != null) return [];
    const copy = ready.audio.find((c) => c.converted_from === a.index && plays.get(c.index));
    return [!plays.get(a.index) && copy ? copy : a];
  });
  // The default track first, then the others in file order.
  const order = [...tracks].sort(
    (a, b) => Number(b.default) - Number(a.default) || a.index - b.index,
  );
  const missing: string[] = [];
  const playable = tracks.filter((a) => plays.get(a.index)).map((a) => a.index);
  for (const [i, a] of order.entries()) {
    if (plays.get(a.index)) {
      const first = order[0];
      return {
        kind: "ok",
        audio: a.index,
        fellBackFrom: i > 0 && first ? audioName(first.codec) : null,
        missing,
        tracks,
        playable,
      };
    }
    missing.push(audioName(a.codec));
  }
  return { kind: "ok", audio: null, fellBackFrom: null, missing, tracks, playable };
}

/** The real browser's answer, through Media Source Extensions and, where there, Media Capabilities. */
export const browserSupports: Supported = async (t, video) => {
  if (typeof MediaSource !== "undefined" && typeof MediaSource.isTypeSupported === "function") {
    if (!MediaSource.isTypeSupported(t)) return false;
  } else if (document.createElement("video").canPlayType(t) === "") {
    // No Media Source (iPhone): native HLS plays what canPlayType accepts.
    return false;
  }
  if (video && typeof navigator !== "undefined" && navigator.mediaCapabilities?.decodingInfo) {
    try {
      const info = await navigator.mediaCapabilities.decodingInfo({
        type: "media-source",
        video: {
          contentType: t,
          width: video.width,
          height: video.height,
          bitrate: Math.max(1, Math.round(video.mbps * 1_000_000)),
          framerate: 24,
        },
      });
      return info.supported;
    } catch {
      // A browser that cannot answer: trust isTypeSupported.
    }
  }
  return true;
};
