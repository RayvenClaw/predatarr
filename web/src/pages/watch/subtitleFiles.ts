/**
 * Subtitle files the viewer adds (docs/specs/streaming.md §38): the server converts the file and
 * answers with its cues, the page puts them on the video as one more text track. Nothing of the
 * file is shown as markup: the server has cleaned the text down to `<i>`, `<b>`, `<u>` and the
 * three entities.
 */
import { api, unwrap, type Schemas } from "../../api/client";
import { hex } from "../nzb-library/image";

export type SubtitleFile = Schemas["SubtitleFile"];

/** The server takes this much; checked here so the answer is instant. */
export const MAX_UPLOAD = 1 << 20;
export const ACCEPT = ".srt,.vtt,.ass,.ssa";
const EXTENSIONS = /\.(srt|vtt|ass|ssa)$/i;

/** The message for a file that will not be sent, or `null`. */
export function refusal(file: { name: string; size: number }): string | null {
  if (!EXTENSIONS.test(file.name)) return "Only .srt, .vtt, .ass and .ssa subtitle files are read.";
  if (file.size === 0) return "That file is empty.";
  if (file.size > MAX_UPLOAD) return "That file is larger than 1 MiB.";
  return null;
}

export async function upload(id: string, file: File, save: boolean) {
  return unwrap(
    api.POST("/api/v1/stream/{id}/subtitle-file", {
      params: { path: { id } },
      body: { name: file.name, data: await hex(file), save },
    }),
  );
}

export const savedFiles = (id: string, signal?: AbortSignal) =>
  unwrap(api.GET("/api/v1/stream/{id}/saved-subtitles", { params: { path: { id } }, signal }));

export const forgetSaved = (id: string, sid: number) =>
  unwrap(
    api.DELETE("/api/v1/stream/{id}/saved-subtitles/{sid}", {
      params: { path: { id, sid } },
    }),
  );

/** The `<video>` inside the player that `from` is part of. */
export function videoWithin(from: Element | null): HTMLVideoElement | null {
  for (let e = from; e; e = e.parentElement) {
    const v = e.querySelector("video");
    if (v) return v;
  }
  return null;
}

/**
 * The cues of `f` as a text track of `video`. Other subtitle tracks are switched off when this
 * one is shown, so two never draw over each other.
 */
/** The tracks this page added (by language and name), as against the release's own. */
const added = new Set<string>();
const trackKey = (t: { language: string; label: string }) => `${t.language}\n${t.label}`;
export const addedHere = (t: { language: string; label: string }) => added.has(trackKey(t));

export function addTrack(video: HTMLVideoElement, f: SubtitleFile, show: boolean): TextTrack {
  if (show) {
    for (const t of Array.from(video.textTracks)) {
      if (t.kind === "subtitles" || t.kind === "captions") t.mode = "disabled";
    }
  }
  const track = video.addTextTrack("subtitles", f.name, f.language === "und" ? "" : f.language);
  for (const c of f.cues) track.addCue(new VTTCue(c.start_ms / 1000, c.end_ms / 1000, c.text));
  track.mode = show ? "showing" : "disabled";
  added.add(trackKey(track));
  return track;
}
