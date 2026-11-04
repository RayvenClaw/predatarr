/**
 * Chapters on the player (docs/specs/streaming.md §39): a strip over the controls cut at the chapter
 * boundaries (a press seeks to that chapter), and the button that skips an intro, a recap or the
 * credits. Titles are text from the file: React shows them as text, never as markup.
 */
import {
  SKIP_LABEL,
  chapterAt,
  clock,
  shares,
  skippable,
  skipTarget,
  type Chapter,
} from "./chapters";
import s from "./Watch.module.css";

export function ChapterStrip({
  chapters,
  at,
  durationMs,
  visible,
  onSeek,
}: {
  chapters: readonly Chapter[];
  at: number;
  durationMs: number;
  visible: boolean;
  onSeek: (seconds: number) => void;
}) {
  const now = chapterAt(chapters, at);
  const widths = shares(chapters, durationMs);
  return (
    <div className={s.chapterStrip} data-visible={visible} role="group" aria-label="Chapters">
      {chapters.map((c, i) => (
        <button
          key={c.start_ms}
          type="button"
          className={s.chapterPart}
          style={{ flex: `${widths[i] ?? 0} 1 0%` }}
          data-current={i === now}
          aria-current={i === now ? "true" : undefined}
          title={`${c.title} (${clock(c.start_ms / 1000)})`}
          aria-label={`${c.title}, from ${clock(c.start_ms / 1000)}`}
          onClick={() => onSeek(c.start_ms / 1000)}
        />
      ))}
    </div>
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
