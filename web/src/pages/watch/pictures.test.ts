import { describe, expect, it } from "vitest";
import { covered, cueAt, KEEP, merge, RETRY_MS, type Loaded } from "./pictures";

const pic = { x: 0, y: 0, width: 10, height: 5, src: "data:image/png;base64,AA==" };
const seg = (
  from_ms: number,
  to_ms: number,
  cues: Loaded["cues"],
  complete = true,
  at = 0,
): Loaded => ({
  from_ms,
  to_ms,
  complete,
  cues,
  at,
});
const cue = (start_ms: number, end_ms: number | null, pictures = [pic]) => ({
  start_ms,
  end_ms,
  frame_width: 1920,
  frame_height: 1080,
  pictures,
});

describe("image subtitles", () => {
  it("shows the last cue that started while it lasts", () => {
    const l = [seg(0, 4000, [cue(1000, 2000), cue(3000, null)])];
    expect(cueAt(l, 500)).toBeNull();
    expect(cueAt(l, 1500)?.start_ms).toBe(1000);
    expect(cueAt(l, 2500)).toBeNull();
    expect(cueAt(l, 3500)?.start_ms).toBe(3000);
  });

  it("lets an open cue run into the next stretch until a clearing cue", () => {
    const l = [seg(0, 4000, [cue(3000, null)]), seg(4000, 8000, [cue(5000, null, [])])];
    expect(cueAt(l, 4500)?.start_ms).toBe(3000);
    expect(cueAt(l, 5500)).toBeNull();
  });

  it("asks again for an incomplete stretch once it is stale, never for a complete one", () => {
    const l = [seg(0, 4000, [], false, 1000), seg(4000, 8000, [])];
    expect(covered(l, 100, 1000 + RETRY_MS - 1)).toBe(true);
    expect(covered(l, 100, 1000 + RETRY_MS)).toBe(false);
    expect(covered(l, 5000, 10 ** 9)).toBe(true);
    expect(covered(l, 9000, 0)).toBe(false);
  });

  it("keeps the nearest stretches and replaces an older answer", () => {
    let l: Loaded[] = [];
    for (let i = 0; i < KEEP + 5; i++) l = merge(l, seg(i * 1000, (i + 1) * 1000, []), 0);
    expect(l).toHaveLength(KEEP);
    expect(l.some((s) => s.from_ms === 0)).toBe(true);
    expect(l.some((s) => s.from_ms === (KEEP + 4) * 1000)).toBe(false);
    l = merge(l, seg(0, 1000, [cue(10, null)]), 0);
    expect(l.filter((s) => s.from_ms === 0)).toHaveLength(1);
    expect(cueAt(l, 20)?.start_ms).toBe(10);
  });
});
