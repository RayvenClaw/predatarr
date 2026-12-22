/**
 * "Add subtitles" on the player (docs/specs/streaming.md §38): a button in the skin's control bar,
 * beside its captions button (BarControls). The viewer picks a subtitle file, the server converts
 * it, and it joins the captions menu. For a stream from the NZB library the file can
 * be kept with the entry: it comes back with every later start. No online search: see §38.
 */
import { useEffect, useId, useRef, useState } from "react";
import { errorMessage } from "../../api/client";
import { useIsViewer } from "../../app/viewer";
import { BarButton, BarCheck, BarHead, BarIcon, useBarMenu } from "./BarControls";
import {
  ACCEPT,
  addTrack,
  forgetSaved,
  refusal,
  savedFiles,
  upload,
  videoWithin,
  type SubtitleFile,
} from "./subtitleFiles";
import s from "./Watch.module.css";

export function SubtitleFiles({
  id,
  libraryId,
  onOpenChange,
}: {
  id: string;
  libraryId: number | null | undefined;
  onOpenChange: (open: boolean) => void;
}) {
  // A viewer gets the saved files' tracks, and cannot add any.
  const viewer = useIsViewer();
  const [keep, setKeep] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [saved, setSaved] = useState<SubtitleFile[]>([]);
  const input = useRef<HTMLInputElement>(null);
  const menu = useId();
  // Each saved file's own track: names repeat ("English (added)" for every English file), so
  // switching tracks off by label would hit the others too.
  const tracks = useRef(new Map<number, TextTrack>());
  const { open, toggle, anchor, trigger, menuProps } = useBarMenu(onOpenChange);

  // Files kept with the entry come back as tracks, switched off until the viewer picks one.
  const loaded = useRef(false);
  useEffect(() => {
    if (libraryId == null || loaded.current) return;
    const ctl = new AbortController();
    let video: HTMLVideoElement | null = null;
    const timer = setInterval(() => {
      // The video element exists once the player has mounted its source.
      video ??= videoWithin(anchor.current);
      if (!video || loaded.current) return;
      loaded.current = true;
      clearInterval(timer);
      savedFiles(id, ctl.signal)
        .then((r) => {
          for (const f of r.subtitles) {
            if (video && f.id != null) tracks.current.set(f.id, addTrack(video, f, false));
          }
          setSaved(r.subtitles);
        })
        .catch(() => {});
    }, 500);
    return () => {
      clearInterval(timer);
      ctl.abort();
    };
  }, [id, libraryId, anchor]);

  const pick = async (file: File | undefined) => {
    if (!file) return;
    const why = refusal(file);
    if (why) return setNote(why);
    const video = videoWithin(anchor.current);
    if (!video) return setNote("The player is not ready.");
    setBusy(true);
    setNote(null);
    try {
      const f = await upload(id, file, keep && libraryId != null);
      const track = addTrack(video, f, true);
      if (f.id != null) {
        tracks.current.set(f.id, track);
        setSaved((list) => [...list, f]);
      }
      setNote(`Added ${f.name} (${f.cues.length} lines).`);
    } catch (e) {
      setNote(errorMessage(e));
    } finally {
      setBusy(false);
      if (input.current) input.current.value = "";
    }
  };

  const forget = async (f: SubtitleFile) => {
    if (f.id == null) return;
    try {
      await forgetSaved(id, f.id);
      setSaved((list) => list.filter((x) => x.id !== f.id));
      // The track stays on the element until the page is left; it is switched off.
      const track = tracks.current.get(f.id);
      if (track) track.mode = "disabled";
      tracks.current.delete(f.id);
    } catch (e) {
      setNote(errorMessage(e));
    }
  };

  return (
    <>
      <div ref={anchor} hidden />
      {!viewer && (
        <BarButton
          slot="subtitles"
          trigger={trigger}
          label="Add subtitles"
          tip="Add subtitles"
          open={open}
          controls={menu}
          onClick={() => toggle(!open)}
        >
          {/* A captions box with a plus at its corner. */}
          <BarIcon>
            <path d="M13.5 5H5.5A2.5 2.5 0 0 0 3 7.5v9A2.5 2.5 0 0 0 5.5 19h13a2.5 2.5 0 0 0 2.5-2.5V13" />
            <path d="M6.5 12.5h3.5M12.5 12.5h2M6.5 15.5h8" />
            <path d="M18.5 3v6M15.5 6h6" />
          </BarIcon>
        </BarButton>
      )}
      {open && (
        <div {...menuProps} id={menu} role="menu" aria-label="Add subtitles">
          <BarHead title="Add subtitles" note=".srt, .vtt, .ass" />
          <button
            type="button"
            role="menuitem"
            className={s.barItem}
            disabled={busy}
            onClick={() => input.current?.click()}
          >
            {busy ? "Reading…" : "Choose a file…"}
          </button>
          {libraryId != null && (
            <button
              type="button"
              role="menuitemcheckbox"
              aria-checked={keep}
              className={s.barItem}
              onClick={() => setKeep(!keep)}
            >
              <span className={s.barItemName}>Keep with the library entry</span>
              <BarCheck />
            </button>
          )}
          {saved.length > 0 && (
            <div role="group" aria-label="Saved with the entry" className={s.barGroup}>
              <div className={s.barGroupName} aria-hidden="true">
                Saved with the entry
              </div>
              {saved.map((f) => (
                <button
                  key={f.id}
                  type="button"
                  role="menuitem"
                  className={s.barItem}
                  onClick={() => void forget(f)}
                >
                  Remove saved: {f.name}
                </button>
              ))}
            </div>
          )}
          {note && (
            <p role="status" className={s.barNote}>
              {note}
            </p>
          )}
        </div>
      )}
      <input
        ref={input}
        type="file"
        accept={ACCEPT}
        hidden
        aria-label="Subtitle file"
        onChange={(e) => void pick(e.target.files?.[0])}
      />
    </>
  );
}
