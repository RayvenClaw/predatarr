/**
 * The chosen image subtitle track, laid over the film inside the skin (so it also shows in full
 * screen). The pictures are placed on a box with the film's own shape, centred in the player like
 * the picture itself, by fractions of the frame the subtitle was drawn for.
 */
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { AHEAD_MS, covered, cueAt, fetchPictures, merge, RETRY_MS, type Loaded } from "./pictures";
import s from "./Watch.module.css";

export function Pictures({
  id,
  track,
  at,
  aspect,
}: {
  id: string;
  track: number;
  /** The playing time, seconds. */
  at: number;
  /** The film's width over its height. */
  aspect: number;
}) {
  const [loaded, setLoaded] = useState<Loaded[]>([]);
  // What is here, for the effect that asks: it runs by time, not on every answer.
  const have = useRef<Loaded[]>([]);
  useEffect(() => {
    have.current = loaded;
  }, [loaded]);
  // One request per second asked for. The server can take seconds to answer, so a request lives
  // on while the film plays and is cancelled only when the track goes away.
  const asking = useRef(new Map<number, AbortController>());
  useEffect(() => {
    const open = asking.current;
    return () => {
      for (const ctrl of open.values()) ctrl.abort();
      open.clear();
    };
  }, [id, track]);
  const [tick, setTick] = useState(0);
  const ms = at * 1000;
  // A bucket of the time: the effect below runs a few times a second, not on every frame.
  const bucket = Math.floor(ms / 500);

  useEffect(() => {
    const now = Date.now();
    const open = asking.current;
    for (const want of [ms, ms + AHEAD_MS]) {
      const key = Math.floor(want / 1000);
      if (covered(have.current, want, now) || open.has(key)) continue;
      const ctrl = new AbortController();
      open.set(key, ctrl);
      fetchPictures(id, track, want, ctrl.signal)
        .then((seg) => {
          if (!ctrl.signal.aborted) setLoaded((l) => merge(l, { ...seg, at: Date.now() }, ms));
        })
        .catch(() => {})
        .finally(() => {
          if (open.get(key) === ctrl) open.delete(key);
        });
    }
    // `ms` moves every frame; its half-second bucket decides when to look again.
  }, [id, track, bucket, tick]); // oxlint-disable-line react-hooks/exhaustive-deps

  // An incomplete answer is asked again a little later, even while paused.
  const incomplete = loaded.some((l) => !l.complete);
  useEffect(() => {
    if (!incomplete) return;
    const t = setTimeout(() => setTick((n) => n + 1), RETRY_MS);
    return () => clearTimeout(t);
  }, [incomplete, tick]);

  const cue = cueAt(loaded, ms);
  if (!cue || cue.frame_width <= 0 || cue.frame_height <= 0) return null;
  const pct = (v: number, of: number) => `${(v / of) * 100}%`;
  return (
    <div className={s.pictures} aria-hidden="true">
      <div className={s.picturesFrame} style={{ "--film-aspect": String(aspect) } as CSSProperties}>
        {cue.pictures.map((p, i) => (
          <img
            key={`${cue.start_ms}-${i}`}
            alt=""
            src={p.src}
            className={s.picture}
            style={{
              left: pct(p.x, cue.frame_width),
              top: pct(p.y, cue.frame_height),
              width: pct(p.width, cue.frame_width),
              height: pct(p.height, cue.frame_height),
            }}
          />
        ))}
      </div>
    </div>
  );
}
