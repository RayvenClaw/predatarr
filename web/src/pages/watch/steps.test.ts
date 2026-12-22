import { describe, expect, it } from "vitest";
import {
  packingText,
  STUCK_MS,
  stepsOf,
  stuckNote,
  waitNote,
  workText,
  type Browser,
} from "./steps";
import { progress } from "./steps.fixture";
import { settled, type StreamInfo } from "./stream";

type Progress = StreamInfo["progress"];

const stream = (phase: string, p: Partial<Progress> = {}): StreamInfo => ({
  id: "s1",
  phase,
  ready: null,
  failure: null,
  saveable: false,
  library_id: null,
  library_poster: false,
  file_name: null,
  download_stopped: false,
  browsable: false,
  notice: null,
  unlockable: false,
  progress: progress(p),
});

const nothing: Browser = { checked: false, canPlay: false };
const states = (info: StreamInfo, browser = nothing, library = false) =>
  stepsOf(info, { library, browser }).map((s) => `${s.key}:${s.state}`);

const timeline = (...phases: [string, number][]) =>
  phases.map(([phase, at_ms]) => ({ phase, at_ms }));

describe("the steps", () => {
  it("marks the running one and times it to now", () => {
    const steps = stepsOf(
      stream("probing", {
        elapsed_ms: 2_500,
        timeline: timeline(["fetching_nzb", 0], ["probing", 400]),
        work: { what: "volumes", done: 3, total: 40 },
      }),
      { library: false, browser: nothing },
    );
    expect(steps.map((s) => s.state).slice(0, 3)).toEqual(["done", "now", "next"]);
    expect(steps[0]?.ms).toBe(400);
    expect(steps[1]).toMatchObject({ ms: 2_100, detail: "Reading RAR volume 3 of 40" });
    expect(steps[2]).toMatchObject({ ms: null, detail: null });
  });

  it("times the file picked last, not the first one opened", () => {
    // The timeline only grows: the file list comes back and another file is opened.
    const steps = stepsOf(
      stream("opening", {
        elapsed_ms: 9_000,
        timeline: timeline(
          ["probing", 0],
          ["checking", 100],
          ["opening", 200],
          ["ready", 700],
          ["browse", 5_000],
          ["opening", 8_000],
        ),
      }),
      { library: true, browser: nothing },
    );
    expect(steps.find((s) => s.key === "opening")).toMatchObject({ state: "now", ms: 1_000 });
  });

  it("leaves the indexer out for a saved release", () => {
    expect(states(stream("checking"), nothing, true)[0]).toBe("probing:done");
  });

  it("marks the step a failed stream stopped in, keeping the ones behind it", () => {
    const info = stream("failed", {
      timeline: timeline(["fetching_nzb", 0], ["probing", 10], ["checking", 20], ["failed", 30]),
      checked: { verdict: "failed", missing: 3, sampled: 20, mbps: 0 },
    });
    expect(states(info)).toEqual([
      "fetching_nzb:done",
      "probing:done",
      "checking:failed",
      "opening:next",
      "browser:next",
      "segment:next",
      "picture:next",
    ]);
    expect(stepsOf(info, { library: false, browser: nothing })[2]?.detail).toBe(
      "20 checked, 3 missing",
    );
  });

  it("does not pass off a remembered speed as measured just now", () => {
    const shown = (remembered: boolean) => {
      const checked = { verdict: "ok" as const, missing: 0, sampled: 16, mbps: 6.5 };
      const info = stream("ready", { checked, remembered });
      const steps = stepsOf(info, { library: true, browser: nothing });
      return steps.find((s) => s.key === "checking")?.detail;
    };
    expect(shown(false)).toBe("16 checked, none missing, 6.5 MB/s");
    expect(shown(true)).toBe("16 checked, none missing, 6.5 MB/s last time");
  });

  it("says where the articles come from", () => {
    const checked = { verdict: "ok" as const, missing: 0, sampled: 16, mbps: 6.5 };
    const texts = (on_disk: Progress["on_disk"]) => {
      const info = stream("ready", { on_disk, checked, segments_building: 1 });
      const steps = stepsOf(info, { library: true, browser: nothing });
      return [steps[0]?.label, steps[1]?.detail, steps[4]?.detail];
    };
    expect(texts("all")).toEqual([
      "Looking at the files on this server",
      "16 checked, none missing",
      "Building from this server",
    ]);
    expect(texts("part")).toEqual([
      "Looking at the files on this server and Usenet",
      "16 checked, none missing, 6.5 MB/s",
      "Building from this server and Usenet",
    ]);
    expect(texts("none")[0]).toBe("Looking at the files on Usenet");
    // Not known yet: no claim is made.
    expect(texts(null)[0]).toBe("Looking at the files");
  });

  it("walks through the browser's part once the server is ready", () => {
    const ready = (p: Partial<Progress> = {}) => stream("ready", p);
    const tail = (info: StreamInfo, b: Browser) => states(info, b).slice(4);
    expect(tail(ready(), nothing)).toEqual(["browser:now", "segment:next", "picture:next"]);
    const checked = { checked: true, canPlay: false };
    expect(tail(ready(), checked)).toEqual(["browser:done", "segment:now", "picture:next"]);
    const built = ready({ segments_built: 1 });
    expect(tail(built, checked)).toEqual(["browser:done", "segment:done", "picture:now"]);
    expect(tail(built, { checked: true, canPlay: true })).toEqual([
      "browser:done",
      "segment:done",
      "picture:done",
    ]);
    // The picture came between two answers from the server: it still had to have a segment.
    expect(tail(ready(), { checked: true, canPlay: true })).toEqual([
      "browser:done",
      "segment:done",
      "picture:done",
    ]);
  });

  it("says what the first segment is up to", () => {
    const detail = (p: Partial<Progress>) =>
      stepsOf(stream("ready", p), { library: false, browser: nothing })[5]?.detail;
    expect(detail({})).toBeNull();
    expect(detail({ segments_building: 1 })).toBe("Building from Usenet");
    expect(detail({ segments_building: 1, segments_failed: 2 })).toBe(
      "Building from Usenet, 2 failed",
    );
    expect(detail({ segments_failed: 2 })).toBe("2 failed");
    expect(detail({ segments_built: 1, last_build_ms: 800 })).toBe("Built in 800 ms");
  });
});

describe("what a step is doing", () => {
  it.each([
    [{ what: "files", done: 2, total: 9 }, "File 2 of 9"],
    [{ what: "contents", done: 1, total: 4 }, "Looking inside the archive: 1 of 4"],
    [{ what: "articles", done: 16, total: 200 }, "16 of 200 articles checked"],
    [{ what: "password", done: 0, total: 0 }, "Opening the archive"],
    [{ what: "speed", done: 0, total: 0 }, "Measuring the download speed"],
    [{ what: "index", done: 0, total: 0 }, "1.0 MB of the file read"],
    // A total of 0 could not be counted.
    [{ what: "files", done: 3, total: 0 }, "File 3"],
    [{ what: "volumes", done: 5, total: 0 }, "Reading RAR volume 5"],
    [{ what: "articles", done: 16, total: 0 }, "16 articles checked"],
  ])("reads %j", (work, text) => {
    expect(workText(progress({ work, bytes_read: 1_048_576 }))).toBe(text);
  });

  it("is nothing without work, and nothing for a kind it does not know", () => {
    expect(workText(progress())).toBeNull();
    expect(workText(progress({ work: { what: "new", done: 0, total: 0 } }))).toBeNull();
  });
});

describe("how a file is posted", () => {
  const file = (over: Partial<NonNullable<Progress["file"]>>) => ({
    container: "ebml",
    packing: "file",
    compressed: false,
    encrypted: false,
    size: 1,
    posted_files: 1,
    ...over,
  });

  it.each([
    [file({}), "plain file"],
    [file({ packing: "split", posted_files: 3 }), "split into 3 pieces"],
    [file({ packing: "rar", posted_files: 1 }), "RAR archive, 1 volume"],
    [
      file({ packing: "7z", posted_files: 2, compressed: true, encrypted: true }),
      "7z archive, 2 volumes, compressed, encrypted",
    ],
    [file({ packing: "zip", posted_files: 1 }), "ZIP archive, 1 volume"],
  ])("%#", (f, text) => {
    expect(packingText(f)).toBe(text);
  });
});

describe("a stuck stream", () => {
  const provider = (over: Partial<Progress["providers"][number]> = {}) => ({
    name: "news",
    in_use: 2,
    max_connections: 20,
    breaker: "closed",
    retry_in_ms: null,
    hold_ms: null,
    dials_failed: 0,
    ...over,
  });
  const quiet = (p: Partial<Progress> = {}) => ({ quiet_ms: STUCK_MS, ...p });

  it("says nothing while things move", () => {
    expect(stuckNote(stream("probing", { quiet_ms: STUCK_MS - 1 }), false)).toBeNull();
  });

  it("blames the indexer while the release file is awaited", () => {
    expect(stuckNote(stream("fetching_nzb", quiet()), false)).toBe(
      "Nothing has moved for 10 s. Waiting for the indexer to answer.",
    );
  });

  it("says a provider asked to try later, and when the next try is", () => {
    const held = provider({ hold_ms: 4_000 });
    expect(stuckNote(stream("probing", quiet({ providers: [held] })), false)).toBe(
      "Nothing has moved for 10 s. Usenet asked predatarr to try later (a connection or rate limit), so it is waiting. The next try is in 4 s.",
    );
    // The other one is out of the picture too: the wait is still the hold's.
    const down = provider({ name: "fill", breaker: "open", retry_in_ms: 60_000 });
    expect(waitNote(stream("ready", { providers: [held, down] }))).toContain("try later");
    // Another provider can still serve: no wait is blamed on the hold.
    expect(waitNote(stream("ready", { providers: [held, provider()] }))).toBeNull();
    expect(waitNote(stream("ready", { providers: [] }))).toBeNull();
    expect(waitNote(stream("ready", { providers: [provider()] }))).toBeNull();
  });

  it("tells a dead provider from a busy one and from plain waiting", () => {
    const open = provider({ breaker: "open", retry_in_ms: 12_000 });
    expect(stuckNote(stream("probing", quiet({ providers: [open] })), false)).toContain(
      "not answering. The next try is in 12 s.",
    );
    const full = provider({ in_use: 20 });
    expect(stuckNote(stream("probing", quiet({ providers: [full] })), false)).toContain(
      "All connections",
    );
    expect(stuckNote(stream("probing", quiet({ providers: [provider()] })), false)).toContain(
      "Waiting for an answer from Usenet.",
    );
    // One provider still working: nothing is blamed on the other.
    const both = [open, provider()];
    expect(stuckNote(stream("probing", quiet({ providers: both })), false)).toContain(
      "Waiting for an answer",
    );
  });

  it("blames no provider for a film read from this server", () => {
    const open = provider({ breaker: "open", retry_in_ms: 12_000 });
    const saved = quiet({ on_disk: "all", providers: [open] });
    expect(stuckNote(stream("probing", saved), false)).toBe(
      "Nothing has moved for 10 s. Waiting for this server's disk.",
    );
    expect(waitNote(stream("ready", saved))).toBeNull();
  });

  it("watches the first segment, and stops at the first picture or a failure", () => {
    const building = quiet({ segments_building: 1 });
    expect(stuckNote(stream("ready", building), false)).not.toBeNull();
    expect(stuckNote(stream("ready", building), true)).toBeNull();
    expect(stuckNote(stream("ready", quiet()), false)).toBeNull();
    expect(stuckNote(stream("failed", quiet()), false)).toBeNull();
  });
});

describe("settled", () => {
  const p = (segments_building: number, quiet_ms: number) =>
    ({ segments_building, quiet_ms }) as StreamInfo["progress"];

  it("keeps the fast poll while something moves or could still get stuck", () => {
    expect(settled(p(1, STUCK_MS * 10))).toBe(false);
    expect(settled(p(0, STUCK_MS - 1))).toBe(false);
  });

  it("slows down on a page that waits for nothing", () => {
    expect(settled(p(0, STUCK_MS))).toBe(true);
  });
});
