import { describe, expect, it } from "vitest";
import {
  inSentence,
  formatBytes,
  formatCount,
  formatCalendarDate,
  formatDate,
  formatDateTime,
  formatDuration,
  formatEpisode,
  formatMs,
  formatShare,
  isForever,
  plural,
  QUEUE_NOTE_LABEL,
} from "./format";

// The server's `ignored_until` for "ignore forever", 4611686018427387903 (i64::MAX / 2), as
// JSON.parse reads it.
const FOREVER = 4.611686018427388e18;

describe("date formatting", () => {
  it("formats a normal second and shows a dash for none", () => {
    expect(formatDateTime(1_700_000_000)).toMatch(/2023/);
    expect(formatDate(1_700_000_000)).toMatch(/2023/);
    expect(formatDateTime(null)).toBe("—");
    expect(formatDate(undefined)).toBe("—");
  });

  it("shows a dash instead of throwing for a second no Date can hold", () => {
    expect(() => formatDateTime(FOREVER)).not.toThrow();
    expect(formatDateTime(FOREVER)).toBe("—");
    expect(formatDate(FOREVER)).toBe("—");
  });

  it("tells the forever sentinel from a real date", () => {
    expect(isForever(FOREVER)).toBe(true);
    expect(isForever(4_102_444_800)).toBe(false); // 2100-01-01
  });
});

describe("formatMs", () => {
  it("reads milliseconds below a second and seconds above", () => {
    expect([0, 12.4, 640, 999, 1000, 1234, 9_960, 61_000].map(formatMs)).toEqual([
      "0 ms",
      "12 ms",
      "640 ms",
      "999 ms",
      "1 s",
      "1.2 s",
      "10 s",
      "61 s",
    ]);
    expect(formatMs(null)).toBe("—");
    expect(formatMs(undefined)).toBe("—");
  });
});

describe("formatShare", () => {
  it("rounds to a whole percent and has no share of nothing", () => {
    expect(formatShare(1, 3)).toBe("33%");
    expect(formatShare(3, 3)).toBe("100%");
    expect(formatShare(0, 0)).toBe("—");
  });
});

describe("count formatting", () => {
  it("groups digits in the browser's locale, as a fresh formatter would", () => {
    expect(formatCount(1_234_567)).toBe(new Intl.NumberFormat().format(1_234_567));
    expect(formatCount(12_345)).toBe("12,345");
    expect(plural(12_345, "title")).toBe("12,345 titles");
    expect(plural(1, "title")).toBe("1 title");
  });
});

describe("queue notes", () => {
  it("names every reason the engine gives for holding a judged download back", () => {
    for (const code of ["arr_would_upgrade", "import_off", "dismissed"]) {
      expect(QUEUE_NOTE_LABEL[code], code).toBeTruthy();
    }
    expect(QUEUE_NOTE_LABEL.arr_would_upgrade).toMatch(/by hand/);
  });
});

describe("formatEpisode", () => {
  it("writes a season alone or with its episode", () => {
    expect(formatEpisode(1)).toBe("S01");
    expect(formatEpisode(1, null)).toBe("S01");
    expect(formatEpisode(1, 2)).toBe("S01E02");
    expect(formatEpisode(12, 345)).toBe("S12E345");
  });
});

describe("calendar dates", () => {
  it("shows the *arr's midnight UTC as that day in every time zone", () => {
    expect(formatCalendarDate(Date.UTC(2021, 4, 20) / 1000)).toMatch(/20/);
    expect(formatCalendarDate(Date.UTC(2021, 4, 20, 23, 59) / 1000)).toMatch(/20/);
    expect(formatCalendarDate(null)).toBe(formatDate(null));
  });
});

describe("sizes and durations at their edges", () => {
  it("rolls a size over to the next unit instead of reading 1024 of the last", () => {
    expect(formatBytes(1023)).toBe("1023 B");
    expect(formatBytes(1048575)).toBe("1.0 MB");
    expect(formatBytes(1073741823)).toBe("1.0 GB");
    expect(formatBytes(1536)).toBe("1.5 KB");
  });

  it("never reads as nothing for a span of under a second", () => {
    expect(formatDuration(0.5)).toBe("0 s");
    expect(formatDuration(0)).toBe("0 s");
    expect(formatDuration(90)).toBe("1 min 30 s");
  });
});

describe("inSentence", () => {
  it("drops a note's own closing full stops, so the sentence around it ends once", () => {
    expect(inSentence("dubbed later.")).toBe("dubbed later");
    expect(inSentence("wait... ")).toBe("wait");
    expect(inSentence("v1.5 is fine")).toBe("v1.5 is fine");
  });
});
