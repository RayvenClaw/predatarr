/**
 * The picture over the seek bar, in the skin's own thumbnail box (docs/specs/streaming.md §44).
 * The skin shows a thumbnail when the film has a metadata track named "thumbnails" whose cues say
 * which picture belongs to which stretch; ours has one cue per segment, and the picture is made in
 * the browser when the pointer rests there (`seekPreview.ts`). The skin keeps its box, its place
 * over the pointer, the spinner while a picture loads and the time under it.
 */
import {
  useCallback,
  useEffect,
  useState,
  useSyncExternalStore,
  type ComponentPropsWithRef,
  type ReactElement,
} from "react";
import type { Ready } from "./codec";
import { MediaDecoder, Previews, canPreview, cueSegment, cueText, loadStarts } from "./seekPreview";

const TRACK = "thumbnails";

/** The film's thumbnails track, made once: a track added by script cannot be taken away again. */
function thumbnailsTrack(video: HTMLVideoElement): TextTrack {
  const had = Array.from(video.textTracks).find((t) => t.kind === "metadata" && t.label === TRACK);
  const track = had ?? video.addTextTrack("metadata", TRACK);
  // Hidden, not disabled: a disabled track has no cues to read.
  track.mode = "hidden";
  return track;
}

function clearCues(track: TextTrack) {
  for (const cue of Array.from(track.cues ?? [])) track.removeCue(cue);
}

/** One cue per segment, then a `change` so the skin reads them: cues alone raise no event. */
export function fillTrack(video: HTMLVideoElement, starts: readonly number[]) {
  const track = thumbnailsTrack(video);
  clearCues(track);
  for (let n = 0; n + 1 < starts.length; n += 1) {
    const from = starts[n] ?? 0;
    const to = starts[n + 1] ?? from;
    if (to > from) track.addCue(new VTTCue(from, to, cueText(n)));
  }
  video.textTracks.dispatchEvent(new Event("change"));
}

export function emptyTrack(video: HTMLVideoElement) {
  const track = Array.from(video.textTracks).find(
    (t) => t.kind === "metadata" && t.label === TRACK,
  );
  if (!track) return;
  clearCues(track);
  video.textTracks.dispatchEvent(new Event("change"));
}

/** Whether the pointer (or a dragging finger) is on the slider this element belongs to. */
function usePointing(el: HTMLElement | null): boolean {
  const subscribe = useCallback(
    (heard: () => void) => {
      const preview = el?.closest(".media-slider-preview");
      if (!preview) return () => {};
      const seen = new MutationObserver(heard);
      seen.observe(preview, {
        attributes: true,
        attributeFilter: ["data-pointing", "data-dragging"],
      });
      return () => seen.disconnect();
    },
    [el],
  );
  return useSyncExternalStore(subscribe, () => {
    const preview = el?.closest(".media-slider-preview");
    // A skin without that box: the picture is asked for whenever the skin shows one.
    if (!preview) return el !== null;
    return preview.hasAttribute("data-pointing") || preview.hasAttribute("data-dragging");
  });
}

type ImgProps = ComponentPropsWithRef<"img"> & { previews: Previews };

/**
 * The skin's thumbnail image, drawn by us: the skin hands over the cue of the moment as `src`, and
 * the picture of that segment takes its place once it is made. Until then the image has no source
 * and the skin shows its spinner; a picture that cannot be made tells the skin so.
 */
export function PreviewImage({ previews, src, ref, ...rest }: ImgProps) {
  const n = cueSegment(src);
  const [img, setImg] = useState<HTMLImageElement | null>(null);
  const pointing = usePointing(img);
  const picture = useSyncExternalStore(previews.subscribe, () => previews.picture(n));
  const gaveUp = useSyncExternalStore(previews.subscribe, () => previews.gaveUp(n));
  useEffect(() => {
    if (n === null || !pointing) return;
    previews.want(n);
    return () => previews.release();
  }, [previews, n, pointing]);
  // The skin waits for the image to load or fail; ours has no source to fail on.
  useEffect(() => {
    if (gaveUp && !picture) img?.dispatchEvent(new Event("error"));
  }, [gaveUp, picture, img]);
  const both = useCallback(
    (node: HTMLImageElement | null) => {
      setImg(node);
      if (typeof ref === "function") return ref(node);
      if (ref) ref.current = node;
    },
    [ref],
  );
  return <img {...rest} ref={both} src={picture} alt="" />;
}

/**
 * What the skin draws its thumbnail with, or nothing where no picture can be made: the release
 * offers none (`ready.previews`), or this browser cannot decode the video outside the player.
 */
export function useSeekPreviews(
  id: string,
  ready: Ready,
  video: HTMLVideoElement | null,
): ReactElement | undefined {
  const able = ready.previews && canPreview(ready.video_codec);
  const [previews, setPreviews] = useState<Previews | null>(null);
  useEffect(() => {
    if (!able || !video) return;
    const p = new Previews(id, new MediaDecoder(ready.video_codec));
    const stop = new AbortController();
    loadStarts(id, stop.signal)
      .then((starts) => {
        if (stop.signal.aborted) return;
        fillTrack(video, starts);
        setPreviews(p);
      })
      // No playlist, no pictures: the seek bar works as it did.
      .catch(() => {});
    return () => {
      stop.abort();
      emptyTrack(video);
      p.dispose();
      setPreviews((now) => (now === p ? null : now));
    };
  }, [able, id, ready.video_codec, video]);
  return previews ? <PreviewImage previews={previews} /> : undefined;
}
