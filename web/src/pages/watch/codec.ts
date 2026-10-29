/**
 * Whether this browser can decode a stream (docs/specs/streaming.md §12.2). Video is never
 * transcoded by the server, so a codec the browser lacks is explained, not worked around.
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

export function videoFamily(codec: string): VideoFamily {
  const c = codec.toLowerCase();
  if (c.startsWith("avc1") || c.startsWith("avc3")) {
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
  return { name: codec, who: "browsers that support this codec" };
}

/** A readable name for an audio codec string. */
export function audioName(codec: string): string {
  const c = codec.toLowerCase();
  if (c.startsWith("mp4a.40")) return "AAC";
  if (c.startsWith("mp4a.6b")) return "MP3";
  if (c === "opus") return "Opus";
  if (c === "flac") return "FLAC";
  if (c === "ac-3") return "Dolby Digital (AC-3)";
  if (c === "ec-3") return "Dolby Digital Plus (E-AC-3)";
  return codec;
}

export type Playability =
  | { kind: "video"; family: VideoFamily; codec: string }
  | {
      kind: "ok";
      /** The audio track to start with; null for a film without sound or none this browser plays. */
      audio: number | null;
      /** The default track could not be played and this one was chosen instead. */
      fellBackFrom: string | null;
      /** Audio codecs the browser cannot decode (all of them when `audio` is null). */
      missing: string[];
    };

const type = (video: string, audio?: string) =>
  `video/mp4; codecs="${audio ? `${video},${audio}` : video}"`;

export async function checkPlayability(ready: Ready, supported: Supported): Promise<Playability> {
  const dims = { width: ready.width, height: ready.height, mbps: ready.health.bitrate_mbps * 8 };
  if (!(await supported(type(ready.video_codec), dims))) {
    return { kind: "video", family: videoFamily(ready.video_codec), codec: ready.video_codec };
  }
  // The default track first, then the others in file order.
  const order = [...ready.audio].sort(
    (a, b) => Number(b.default) - Number(a.default) || a.index - b.index,
  );
  const missing: string[] = [];
  for (const [i, a] of order.entries()) {
    if (await supported(type(ready.video_codec, a.codec))) {
      const first = order[0];
      return {
        kind: "ok",
        audio: a.index,
        fellBackFrom: i > 0 && first ? audioName(first.codec) : null,
        missing,
      };
    }
    missing.push(audioName(a.codec));
  }
  return { kind: "ok", audio: null, fellBackFrom: null, missing };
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
