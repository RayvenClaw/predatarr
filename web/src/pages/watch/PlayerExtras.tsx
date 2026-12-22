/**
 * What predatarr adds inside the Video.js skin (docs/specs/streaming.md §12.3): the buttons in its
 * control bar (the chapters, moments, adding subtitles, casting, the picture shader), the track menus, "Waiting for Usenet…", the saved position, the lock-screen title and putting the player's state
 * back after an audio switch. Everything here reads and drives the player through its store.
 */
import {
  selectControls,
  selectError,
  selectPlayback,
  selectPlaybackRate,
  selectSource,
  selectTextTrack,
  selectTime,
  usePlayer,
} from "@videojs/react";
import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { BarProvider } from "./BarControls";
import { audioLabel, type Ready } from "./codec";
import { CastMenu } from "./Cast";
import { ChapterMenu, SkipButton, useChapterTrack } from "./Chapters";
import { Moments } from "./Moments";
import { Pictures } from "./Pictures";
import { SubtitleFiles } from "./SubtitleFiles";
import { addedHere } from "./subtitleFiles";
import { useDismiss } from "./useDismiss";
import { chooseSubtitle, lang2, loadPrefs, rememberSubtitle, savePrefs } from "./langPrefs";
import { savePosition, sharePosition, WATCHED_AT } from "./resume";
import type { Status } from "./recovery";
import { ShaderMenu } from "./ShaderMenu";
import { OFF as SHADER_OFF, type Choice } from "./shaders/catalogue";
import s from "./Watch.module.css";

const SAVE_EVERY = 5;
/** The server's copy is for another device, so it can lag; pausing or stopping sends it at once. */
const SHARE_EVERY_MS = 30_000;

/** What an audio switch must carry over to the new source. */
export type Resume = { time: number; paused: boolean };

type Caption = { language: string; label: string };

/** The track of the new source that is the one the viewer had (same language and name). */
export function sameCaption<T extends Caption & { id: string }>(
  tracks: readonly T[],
  want: Caption | null,
): T | undefined {
  if (!want) return undefined;
  return tracks.find((t) => t.language === want.language && t.label === want.label);
}

type Item = { index: number; label: string; disabled?: boolean };

/** A button over the film with a menu of tracks to choose one from (audio, image subtitles). */
function TrackMenu({
  label,
  button,
  items,
  current,
  visible,
  onPick,
  onOpenChange,
}: {
  label: string;
  button: string;
  items: Item[];
  current: number | null;
  visible: boolean;
  onPick: (index: number) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const wrap = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const toggle = (next: boolean) => {
    setOpen(next);
    onOpenChange(next);
  };

  // Open: focus goes to the track in use.
  useEffect(() => {
    if (!open) return;
    const items = wrap.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]');
    const current = wrap.current?.querySelector<HTMLElement>('[aria-checked="true"]');
    (current ?? items?.[0])?.focus();
  }, [open]);
  useDismiss(open, wrap, () => toggle(false), trigger);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!open) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const items = [
      ...(wrap.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]:not(:disabled)') ??
        []),
    ];
    const at = items.indexOf(document.activeElement as HTMLElement);
    items[(at + step + items.length) % items.length]?.focus();
  };

  return (
    <div ref={wrap} className={s.audioWrap} data-visible={visible} onKeyDown={onKeyDown}>
      <button
        ref={trigger}
        type="button"
        className={s.audioBtn}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={id}
        aria-label={label}
        onClick={() => toggle(!open)}
      >
        {button}
      </button>
      {open && (
        <div id={id} role="menu" aria-label={label} className={s.menu}>
          {items.map((a) => (
            <button
              key={a.index}
              type="button"
              role="menuitemradio"
              aria-checked={a.index === current}
              disabled={a.disabled}
              className={s.menuItem}
              onClick={() => {
                toggle(false);
                if (a.index !== current) onPick(a.index);
              }}
            >
              {a.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** "Off" in the image subtitle menu. */
const OFF = -1;

export function PlayerExtras({
  id,
  ready,
  audio,
  playable,
  onSwitchAudio,
  onCanPlay,
  onFrame,
  waitNote,
  fromDisk = false,
  libraryId,
  canMark = false,
  shader = SHADER_OFF,
  onShader,
  shaderNote,
  recovery = "ok",
  video = null,
}: {
  /** The stream, for its image subtitles. */
  id: string;
  /** The library entry being watched, so the library can show where it stands. */
  libraryId?: number | null;
  /** Moments can be saved: the release is in the library, or this viewer may put it there. */
  canMark?: boolean;
  ready: Ready;
  audio: number | null;
  /** The audio tracks this browser can decode; all of them when not given. */
  playable?: readonly number[];
  onSwitchAudio: (audio: number, resume: Resume) => void;
  /** Enough of the film arrived to show a picture. */
  onCanPlay?: () => void;
  onFrame?: () => void;
  /** Why Usenet is not answering, while it is not. */
  waitNote?: string | null;
  /** Every article is read from this server, none from Usenet. */
  fromDisk?: boolean;
  /** The picture shader in use (§41) and how to pick another; no menu without `onShader`. */
  shader?: Choice;
  onShader?: (choice: Choice) => void;
  /** Why the shader turned itself off. */
  shaderNote?: string | null;
  /** Whether the player is getting back on its feet after an error (§12.8), or gave up. */
  recovery?: Status;
  /** The element playing the film, for the chapters the skin reads from it. */
  video?: HTMLVideoElement | null;
}) {
  const time = usePlayer(selectTime);
  const playback = usePlayer(selectPlayback);
  const controls = usePlayer(selectControls);
  const rate = usePlayer(selectPlaybackRate);
  const tracks = usePlayer(selectTextTrack);
  const source = usePlayer(selectSource);
  const error = usePlayer(selectError);
  const [menuOpen, setMenuOpen] = useState(false);
  const [picturesOpen, setPicturesOpen] = useState(false);
  const [castOpen, setCastOpen] = useState(false);
  const [chaptersOpen, setChaptersOpen] = useState(false);
  const [filesOpen, setFilesOpen] = useState(false);
  const [shaderOpen, setShaderOpen] = useState(false);
  const [momentsOpen, setMomentsOpen] = useState(false);
  // The film went to a TV: this player stops, so that the two do not play at once. A ref keeps the
  // callback the same, as the cast menu listens to the TV for as long as it lives.
  const pauseRef = useRef<(() => void) | undefined>(undefined);
  const pause = playback?.pause;
  useEffect(() => {
    pauseRef.current = pause;
  }, [pause]);
  const onRemote = useCallback((remote: boolean) => {
    if (remote) pauseRef.current?.();
  }, []);
  // The image subtitle track shown; the file's default one to start with.
  const [picture, setPicture] = useState<number>(
    () => ready.image_subtitles.find((t) => t.default || t.forced)?.index ?? OFF,
  );

  // The state to put back once the source of an audio switch can play.
  const pending = useRef<{ rate: number; caption: Caption | null; from: string } | null>(null);
  const saved = useRef(0);
  const shared = useRef(0);
  /** The playing time last sent to the server. */
  const sharedAt = useRef(0);
  const duration = time?.duration ?? 0;
  const at = time?.currentTime ?? 0;

  // The position, every few seconds and when playback stops.
  const paused = playback?.paused ?? true;
  const share = useCallback(
    (seconds: number, length: number, keepalive = false) => {
      const kept = savePosition(ready.resume_key, seconds, length, Date.now());
      sharedAt.current = seconds;
      sharePosition(
        ready.resume_key,
        kept,
        {
          ...(length > 0 ? { duration: Math.round(length) } : {}),
          ...(length > 0 && seconds >= length * WATCHED_AT ? { watched: true } : {}),
          ...(libraryId != null ? { library: libraryId } : {}),
        },
        { keepalive },
      );
    },
    [ready.resume_key, libraryId],
  );
  useEffect(() => {
    if (!(at > 0) || (!paused && Math.abs(at - saved.current) < SAVE_EVERY)) return;
    saved.current = at;
    const now = Date.now();
    if (!paused && now - shared.current < SHARE_EVERY_MS) {
      savePosition(ready.resume_key, at, duration, now);
      return;
    }
    shared.current = now;
    share(at, duration);
  }, [at, paused, duration, ready.resume_key, share]);
  // Leaving the film or closing the page sends where it stands, so that the other devices do not
  // start up to half a minute earlier. The request outlives the page.
  const last = useRef({ at, duration });
  useEffect(() => {
    last.current = { at, duration };
  }, [at, duration]);
  useEffect(() => {
    const leave = () => {
      const { at: seconds, duration: length } = last.current;
      if (seconds > 0 && seconds !== sharedAt.current) share(seconds, length, true);
    };
    window.addEventListener("pagehide", leave);
    return () => {
      window.removeEventListener("pagehide", leave);
      leave();
    };
  }, [share]);

  // The lock screen and the media notification show the release name.
  useEffect(() => {
    if (typeof navigator === "undefined" || !("mediaSession" in navigator)) return;
    navigator.mediaSession.metadata = new MediaMetadata({ title: ready.release_name });
    return () => {
      navigator.mediaSession.metadata = null;
    };
  }, [ready.release_name]);

  // Keep the controls up while the audio menu is open.
  const anyOpen =
    menuOpen || picturesOpen || castOpen || chaptersOpen || filesOpen || shaderOpen || momentsOpen;
  const lock = controls?.requestControlsLock;
  useEffect(() => {
    if (!anyOpen || !lock) return;
    return lock();
  }, [anyOpen, lock]);

  // An error being recovered from is not the viewer's business: no dialog over the film. Only one
  // that comes before the recovery could take it in hand (a race at the very start) gets here.
  const failure = error?.error;
  const dismiss = error?.dismissError;
  useEffect(() => {
    if (recovery === "reconnecting" && failure) dismiss?.();
  }, [recovery, failure, dismiss]);

  // After an audio switch: the speed and the caption track come back with the new source.
  const canPlay = source?.canPlay ?? false;
  useEffect(() => {
    if (canPlay) onCanPlay?.();
  }, [canPlay, onCanPlay]);
  const current = source?.currentSrc ?? "";
  const setRate = rate?.setPlaybackRate;
  const select = tracks?.selectSubtitlesTrack;
  const trackList = tracks?.textTrackList;

  // The subtitles to start with, from the viewer's language wishes (§31): once, when the tracks are
  // there. hls.js has already chosen the file's DEFAULT track by then; this overrides it. FORCED is
  // not looked at by hls.js or the skin, so it is only acted on here.
  const audioLang = lang2(ready.audio.find((a) => a.index === audio)?.language);
  const applied = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    if (applied.current !== undefined || !select || !trackList) return;
    // The release's tracks only: a file added on the page (§38) can come before them.
    const list = trackList.filter(
      (t) => (t.kind === "subtitles" || t.kind === "captions") && !addedHere(t),
    );
    if (list.length === 0 || list.length < ready.subtitles.length) return;
    const wanted = chooseSubtitle(ready.subtitles, audioLang, loadPrefs());
    // The release's tracks come in the order of the file's: the nth subtitle track is `subs/n`.
    const track = wanted === undefined || wanted === null ? undefined : list[wanted];
    applied.current = wanted === undefined ? "" : (track?.id ?? null);
    if (wanted === null) select(null);
    else if (track) select(track.id);
  }, [trackList, select, audioLang, ready.subtitles]);
  // What the viewer picks afterwards is remembered for the sound language that plays.
  const showingId = trackList?.find(
    (t) => t.mode === "showing" && (t.kind === "subtitles" || t.kind === "captions"),
  );
  const shownKey = showingId ? showingId.id : null;
  const lastShown = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    if (applied.current === undefined) return;
    if (lastShown.current === undefined) {
      lastShown.current = shownKey;
      return;
    }
    if (lastShown.current === shownKey) return;
    lastShown.current = shownKey;
    const language = lang2(showingId?.language);
    savePrefs(rememberSubtitle(loadPrefs(), audioLang, shownKey === null ? "off" : language));
  }, [shownKey, showingId, audioLang]);
  useEffect(() => {
    const p = pending.current;
    // Only the new source counts: until it replaces the old one, canPlay still describes the old.
    if (!p || !canPlay || current === p.from) return;
    pending.current = null;
    setRate?.(p.rate);
    const t = sameCaption(trackList ?? [], p.caption);
    if (t) select?.(t.id);
  }, [canPlay, current, setRate, select, trackList]);

  const pick = (index: number) => {
    const showing = tracks?.textTrackList.find(
      (t) => t.mode === "showing" && t.kind !== "metadata",
    );
    pending.current = {
      rate: rate?.playbackRate ?? 1,
      caption: showing ? { language: showing.language, label: showing.label } : null,
      from: current,
    };
    onSwitchAudio(index, { time: at, paused });
  };

  // Only worth showing when there is something to choose. It stays mounted and fades with the
  // skin's controls, so a touch that wakes the controls can reach it.
  const visible = controls?.controlsVisible === true || anyOpen;
  const seek = time?.seek;
  const goTo = useCallback((seconds: number) => void seek?.(seconds), [seek]);
  const chapters = ready.chapters ?? [];
  useChapterTrack(video, chapters);
  const pictureItems: Item[] = [
    { index: OFF, label: "Off" },
    ...ready.image_subtitles.map((t) => ({
      index: t.index,
      label: t.name || t.language || `Subtitles ${t.index + 1}`,
    })),
  ];
  return (
    <>
      {picture !== OFF && (
        <Pictures
          id={id}
          track={picture}
          at={at}
          aspect={ready.width > 0 && ready.height > 0 ? ready.width / ready.height : 16 / 9}
        />
      )}
      <SkipButton chapters={chapters} at={at} onSeek={goTo} />
      <div className={s.menus}>
        {ready.image_subtitles.length > 0 && (
          <TrackMenu
            label="Picture subtitles"
            button="Subs"
            items={pictureItems}
            current={picture}
            visible={visible}
            onPick={setPicture}
            onOpenChange={setPicturesOpen}
          />
        )}
        {ready.audio.length > 1 && (
          <TrackMenu
            label="Audio track"
            button="Audio"
            items={ready.audio.map((a) => {
              const cannot = playable !== undefined && !playable.includes(a.index);
              return {
                index: a.index,
                label: cannot ? `${audioLabel(a)} · cannot play here` : audioLabel(a),
                disabled: cannot,
              };
            })}
            current={audio}
            visible={visible}
            onPick={pick}
            onOpenChange={setMenuOpen}
          />
        )}
      </div>
      {/* In the skin's control bar, beside its captions and settings buttons. */}
      <BarProvider visible={visible}>
        {chapters.length > 1 && (
          <ChapterMenu chapters={chapters} at={at} onSeek={goTo} onOpenChange={setChaptersOpen} />
        )}
        {canMark && (
          <Moments
            id={id}
            video={ready.resume_key}
            libraryId={libraryId}
            at={at}
            duration={duration}
            onSeek={goTo}
            onOpenChange={setMomentsOpen}
          />
        )}
        <SubtitleFiles id={id} libraryId={libraryId} onOpenChange={setFilesOpen} />
        <CastMenu id={id} audio={audio} at={at} onRemote={onRemote} onOpenChange={setCastOpen} />
        {onShader && (
          <ShaderMenu shader={shader} onShader={onShader} onOpenChange={setShaderOpen} />
        )}
      </BarProvider>
      {onFrame && paused && at > 0 && (
        <button type="button" className={s.frameBtn} onClick={onFrame}>
          Use this frame as poster
        </button>
      )}
      {shaderNote && (
        <p role="status" className={s.shaderNote}>
          {shaderNote}
        </p>
      )}
      {recovery === "reconnecting" && (
        <p role="status" className={s.waiting}>
          Reconnecting…
          <span className={s.waitNote}>
            {waitNote ?? "The film carries on from here once the stream answers again."}
          </span>
        </p>
      )}
      {recovery === "failed" && (
        <p role="alert" className={s.waiting}>
          Playback stopped
          <span className={s.waitNote}>
            This browser could not decode this part of the video. Reload the page to try again.
          </span>
        </p>
      )}
      {recovery === "ok" && playback?.waiting && !paused && (
        <p role="status" className={s.waiting}>
          {fromDisk ? "Loading from this server…" : "Waiting for Usenet…"}
          {waitNote && <span className={s.waitNote}>{waitNote}</span>}
        </p>
      )}
    </>
  );
}
