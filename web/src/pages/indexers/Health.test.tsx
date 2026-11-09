import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { LimitNote } from "./Health";

describe("limit note", () => {
  it("says a healthy indexer is out of searches, and offers to forget a learned limit", () => {
    const forget = vi.fn();
    render(
      <LimitNote
        ix={{ name: "Tracker", limited: "learned_limit_reached", learned_queries_per_day: 25 }}
        onForget={forget}
      />,
    );
    expect(screen.getByText(/Out of searches for today by the limit learned/)).toBeTruthy();
    expect(screen.getByText(/Learned limit: 25 searches a day/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Forget the learned limit of Tracker" }));
    expect(forget).toHaveBeenCalledOnce();
  });

  it("shows nothing for an indexer with neither", () => {
    const { container } = render(
      <LimitNote ix={{ name: "x", limited: null, learned_queries_per_day: null }} />,
    );
    expect(container.textContent).toBe("");
  });
});
