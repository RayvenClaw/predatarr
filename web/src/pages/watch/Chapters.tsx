/**
 * Chapters on the player (docs/specs/streaming.md §39), in the skin's own controls: its seek bar
 * cut at the chapter boundaries with the chapter's name over the pointer, the name of the chapter
 * that plays in the control bar, opening the list of all of them, and the button that skips an
 * intro, a recap or the credits. Titles are text from the file: shown as text, never as markup.
 */
import { useEffect, useId } from "react";
import { BarButton, BarCheck, BarHead, BarIcon, useBarMenu } from "./BarControls";
import { SKIP_LABEL, chapterAt, clock, skippable, skipTarget, type Chapter } from "./chapters";
import { keepCues, scriptTrack } from "./tracks";
import s from "./Watch.module.css";

/**
 * Gives the skin the film's chapters as a text track of the kind `chapters`: its seek bar is then
 * cut at the chapter boundaries and the name of the chapter under the pointer shows over it.
 */
export function useChapterTrack(video: HTMLVideoElement | null, chapters: readonly Chapter[]) {
  // By value: the stream's info is asked for again and again, and each answer is a new list.
  const key = JSON.stringify(
    chapters.filter((c) => c.end_ms > c.start_ms).map((c) => [c.start_ms, c.end_ms, c.title]),
  );
  useEffect(() => {
    const list = JSON.parse(key) as [number, number, string][];
    if (!video || list.length < 2 || typeof VTTCue === "undefined") return;
    const cues = list.map(([from, to, title]) => new VTTCue(from / 1000, to / 1000, title));
    return keepCues(video, scriptTrack(video, "chapters", "Chapters"), cues);
  }, [video, key]);
}

/**
 * The chapter that plays, as a button in the control bar after the seek bar, and the list it
 * opens: every chapter with its start, the one that plays ticked; choosing one seeks to its start.
 */
export function ChapterMenu({
  chapters,
  at,
  onSeek,
  onOpenChange,
}: {
  chapters: readonly Chapter[];
  at: number;
  onSeek: (seconds: number) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const id = useId();
  const { open, toggle, anchor, trigger, menuProps } = useBarMenu(onOpenChange);
  const now = chapterAt(chapters, at);
  const title = chapters[now]?.title ?? "Chapters";

  const choose = (c: Chapter) => {
    toggle(false);
    trigger.current?.focus({ preventScroll: true });
    onSeek(c.start_ms / 1000);
  };

  return (
    <>
      <div ref={anchor} hidden />
      <BarButton
        slot="chapters"
        trigger={trigger}
        label="Chapters"
        description={chapters[now]?.title}
        tip="Chapters"
        open={open}
        controls={id}
        text={title}
        onClick={() => toggle(!open)}
      >
        {/* A list: three lines with their bullets. */}
        <BarIcon>
          <path d="M9 6h11M9 12h11M9 18h11" />
          <path d="M4.5 6h.01M4.5 12h.01M4.5 18h.01" />
        </BarIcon>
      </BarButton>
      {open && (
        <div {...menuProps} id={id} role="menu" aria-label="Chapters">
          <BarHead title="Chapters" note={`${Math.max(now, 0) + 1} of ${chapters.length}`} />
          {chapters.map((c, i) => (
            <button
              key={c.start_ms}
              type="button"
              role="menuitemradio"
              aria-checked={i === now}
              // The start is read after the name, not as part of it.
              aria-label={c.title}
              aria-description={`Starts at ${clock(c.start_ms / 1000)}`}
              className={s.barItem}
              data-chapter=""
              onClick={() => choose(c)}
            >
              <span className={s.chapterStart} aria-hidden="true">
                {clock(c.start_ms / 1000)}
              </span>
              <span className={s.barItemName}>{c.title}</span>
              <BarCheck />
            </button>
          ))}
        </div>
      )}
    </>
  );
}

export function SkipButton({
  chapters,
  at,
  onSeek,
}: {
  chapters: readonly Chapter[];
  at: number;
  onSeek: (seconds: number) => void;
}) {
  const c = skippable(chapters, at);
  if (!c?.skip) return null;
  return (
    <button type="button" className={s.skipBtn} onClick={() => onSeek(skipTarget(c))}>
      {SKIP_LABEL[c.skip]}
    </button>
  );
}
