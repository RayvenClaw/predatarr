/**
 * "Add subtitles" on the player (docs/specs/streaming.md §38): the viewer picks a subtitle file, the
 * server converts it, and it joins the captions menu. For a stream from the NZB library the file can
 * be kept with the entry: it comes back with every later start. No online search: see §38.
 */
import { useEffect, useId, useRef, useState } from "react";
import { errorMessage } from "../../api/client";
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
import { useDismiss } from "./useDismiss";
import s from "./Watch.module.css";

export function SubtitleFiles({
  id,
  libraryId,
  visible,
  onOpenChange,
}: {
  id: string;
  libraryId: number | null | undefined;
  visible: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [keep, setKeep] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [saved, setSaved] = useState<SubtitleFile[]>([]);
  const wrap = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useId();
  // Each saved file's own track: names repeat ("English (added)" for every English file), so
  // switching tracks off by label would hit the others too.
  const tracks = useRef(new Map<number, TextTrack>());
  const toggle = (next: boolean) => {
    setOpen(next);
    onOpenChange(next);
  };

  useDismiss(open, wrap, () => toggle(false), trigger);

  // Files kept with the entry come back as tracks, switched off until the viewer picks one.
  const loaded = useRef(false);
  useEffect(() => {
    if (libraryId == null || loaded.current) return;
    const ctl = new AbortController();
    let video: HTMLVideoElement | null = null;
    const timer = setInterval(() => {
      // The video element exists once the player has mounted its source.
      video ??= videoWithin(wrap.current);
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
  }, [id, libraryId]);

  const pick = async (file: File | undefined) => {
    if (!file) return;
    const why = refusal(file);
    if (why) return setNote(why);
    const video = videoWithin(wrap.current);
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
    <div ref={wrap} className={s.audioWrap} data-visible={visible || open}>
      <button
        ref={trigger}
        type="button"
        className={s.audioBtn}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={menu}
        onClick={() => toggle(!open)}
      >
        Add subtitles
      </button>
      {open && (
        <div id={menu} role="menu" aria-label="Add subtitles" className={s.menu}>
          <button
            type="button"
            role="menuitem"
            className={s.menuItem}
            disabled={busy}
            onClick={() => input.current?.click()}
          >
            {busy ? "Reading…" : "Choose a file (.srt, .vtt, .ass)…"}
          </button>
          {libraryId != null && (
            <button
              type="button"
              role="menuitemcheckbox"
              aria-checked={keep}
              className={s.menuItem}
              onClick={() => setKeep(!keep)}
            >
              {keep ? "✓ " : ""}Keep with the library entry
            </button>
          )}
          {saved.map((f) => (
            <button
              key={f.id}
              type="button"
              role="menuitem"
              className={s.menuItem}
              onClick={() => void forget(f)}
            >
              Remove saved: {f.name}
            </button>
          ))}
          {note && (
            <p role="status" className={s.menuNote}>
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
    </div>
  );
}
