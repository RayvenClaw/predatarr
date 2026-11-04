import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ChapterStrip, SkipButton } from "./Chapters";
import type { Chapter } from "./chapters";

const list: Chapter[] = [
  { start_ms: 0, end_ms: 60_000, title: "Opening", skip: "intro" },
  { start_ms: 60_000, end_ms: 600_000, title: "Part <b>one</b>", skip: null },
];

describe("chapter strip and skip button", () => {
  it("seeks to the chapter that is pressed and shows titles as plain text", () => {
    const seek = vi.fn();
    render(<ChapterStrip chapters={list} at={10} durationMs={600_000} visible onSeek={seek} />);
    const part = screen.getByRole("button", { name: "Part <b>one</b>, from 1:00" });
    fireEvent.click(part);
    expect(seek).toHaveBeenCalledWith(60);
    expect(
      screen.getByRole("button", { name: "Opening, from 0:00" }).getAttribute("aria-current"),
    ).toBe("true");
    expect(document.querySelector("b")).toBeNull();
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
