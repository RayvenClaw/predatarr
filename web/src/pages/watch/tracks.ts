/**
 * Text tracks the page writes for the skin to read (docs/specs/streaming.md §39, §44): the film's
 * chapters and the cues of its seek pictures. The skin reads a track's cues when the track list says
 * `change`, and hls.js empties every text track of the element each time it loads a playlist (a
 * switch to other sound, a recovery), ours among them. So the cues are written again whenever the
 * element starts on a source and they are found gone.
 */

/** The element's track of that kind and name, made once: a track added by script cannot be removed. */
export function scriptTrack(
  video: HTMLVideoElement,
  kind: TextTrackKind,
  label: string,
): TextTrack {
  const had = Array.from(video.textTracks).find((t) => t.kind === kind && t.label === label);
  return had ?? video.addTextTrack(kind, label);
}

function clear(track: TextTrack) {
  for (const cue of Array.from(track.cues ?? [])) track.removeCue(cue);
}

/** The events after which a source's playlist has been loaded, so that the cues may be gone. */
const SOURCE_EVENTS = ["loadstart", "loadedmetadata", "durationchange"] as const;

/**
 * Keeps `cues` on the track for as long as the returned function is not called; that call takes
 * them away again. Cues alone raise no event, so each write ends with a `change` on the track list.
 */
export function keepCues(
  video: HTMLVideoElement,
  track: TextTrack,
  cues: readonly TextTrackCue[],
): () => void {
  const write = () => {
    // Hidden, not disabled: a disabled track has no cues to read.
    track.mode = "hidden";
    clear(track);
    for (const cue of cues) track.addCue(cue);
    video.textTracks.dispatchEvent(new Event("change"));
  };
  const check = () => {
    if (track.mode === "disabled" || (track.cues?.length ?? 0) !== cues.length) write();
  };
  write();
  for (const name of SOURCE_EVENTS) video.addEventListener(name, check);
  return () => {
    for (const name of SOURCE_EVENTS) video.removeEventListener(name, check);
    if (track.mode === "disabled") track.mode = "hidden";
    clear(track);
    video.textTracks.dispatchEvent(new Event("change"));
  };
}
