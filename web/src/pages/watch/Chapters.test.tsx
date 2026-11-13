import { fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ChapterMenu, SkipButton, useChapterTrack } from "./Chapters";
import type { Chapter } from "./chapters";
import { FakeVTTCue, fakeVideo } from "./tracks.fixture";

const list: Chapter[] = [
  { start_ms: 0, end_ms: 60_000, title: "Opening", skip: "intro" },
  { start_ms: 60_000, end_ms: 600_000, title: "Part <b>one</b>", skip: null },
];

describe("chapters in the player's controls", () => {
  beforeEach(() => vi.stubGlobal("VTTCue", FakeVTTCue));
  afterEach(() => vi.unstubAllGlobals());

  it("gives the skin a chapters track with one cue per chapter", () => {
    const { video, tracks } = fakeVideo();
    const hook = renderHook(({ chapters }) => useChapterTrack(video, chapters), {
      initialProps: { chapters: list },
    });
    expect(tracks).toHaveLength(1);
    expect(tracks[0]).toMatchObject({ kind: "chapters", mode: "hidden" });
    expect(tracks[0]?.cues.map((c) => [c.startTime, c.endTime, c.text])).toEqual([
      [0, 60, "Opening"],
      [60, 600, "Part <b>one</b>"],
    ]);
    // The same chapters in a new answer of the stream's info: nothing is written again.
    const changed = vi.fn();
    video.textTracks.addEventListener("change", changed);
    hook.rerender({ chapters: list.map((c) => ({ ...c })) });
    expect(changed).not.toHaveBeenCalled();
    // hls.js empties the track for the playlist of another sound track: the chapters come back.
    tracks[0]?.cues.splice(0);
    video.dispatchEvent(new Event("loadedmetadata"));
    expect(tracks[0]?.cues).toHaveLength(2);
    // Another film on the same element, without chapters: the old ones go.
    hook.rerender({ chapters: [] });
    expect(tracks[0]?.cues).toEqual([]);
  });

  it("makes no track for a film without chapters, or with one", () => {
    const { video, tracks } = fakeVideo();
    renderHook(() => useChapterTrack(video, list.slice(0, 1)));
    expect(tracks).toEqual([]);
  });

  it("names the chapter that plays and lists them all, titles as plain text", () => {
    const seek = vi.fn();
    const opened = vi.fn();
    const view = render(
      <ChapterMenu chapters={list} at={10} onSeek={seek} onOpenChange={opened} />,
    );
    const button = screen.getByRole("button", { name: "Chapters" });
    expect(button.textContent).toBe("Opening");
    expect(button.getAttribute("aria-description")).toBe("Opening");
    expect(screen.queryByRole("menu")).toBeNull();

    fireEvent.click(button);
    expect(opened).toHaveBeenLastCalledWith(true);
    const menu = screen.getByRole("menu", { name: "Chapters" });
    expect(menu.textContent).toContain("1 of 2");
    const items = screen.getAllByRole("menuitemradio");
    expect(
      items.map((i) => [i.getAttribute("aria-label"), i.getAttribute("aria-checked")]),
    ).toEqual([
      ["Opening", "true"],
      ["Part <b>one</b>", "false"],
    ]);
    expect(items[1]?.getAttribute("aria-description")).toBe("Starts at 1:00");
    expect(document.querySelector("b")).toBeNull();
    // The one that plays has the focus, and the arrow keys walk the list.
    expect(document.activeElement).toBe(items[0]);
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(items[1]);

    // Choosing one seeks to its start, closes the list and gives the button the focus back.
    if (items[1]) fireEvent.click(items[1]);
    expect(seek).toHaveBeenCalledWith(60);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(opened).toHaveBeenLastCalledWith(false);
    expect(document.activeElement).toBe(button);

    // The film moved on: the button names the next chapter.
    view.rerender(<ChapterMenu chapters={list} at={61} onSeek={seek} onOpenChange={opened} />);
    expect(button.textContent).toBe("Part <b>one</b>");
  });

  it("offers the skip only while a named chapter plays, and jumps to its end", () => {
    const seek = vi.fn();
    const { rerender } = render(<SkipButton chapters={list} at={5} onSeek={seek} />);
    fireEvent.click(screen.getByRole("button", { name: "Skip intro" }));
    expect(seek).toHaveBeenCalledWith(60);
    rerender(<SkipButton chapters={list} at={100} onSeek={seek} />);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
