import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { LoadMore } from "./LoadMore";

const query = (over = {}) => ({
  data: { pages: [[]] },
  fetchNextPage: vi.fn(async () => ({
    data: { pages: [[], []] },
    hasNextPage: false,
    isFetchNextPageError: false,
  })),
  hasNextPage: true,
  isFetchingNextPage: false,
  isFetchNextPageError: false,
  error: null,
  ...over,
});

describe("LoadMore", () => {
  it("asks for the next page without cancelling a refresh, and says how far the list is", () => {
    const q = query();
    render(<LoadMore query={q} shown="50" total="120" />);
    fireEvent.click(screen.getByRole("button", { name: "Load more (50 of 120)" }));
    expect(q.fetchNextPage).toHaveBeenCalledWith({ cancelRefetch: false });
  });

  it("is gone at the end of the list", () => {
    render(<LoadMore query={query({ hasNextPage: false })} />);
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("tells a failed page beside the button, which stays", () => {
    const error = new Error("x");
    render(<LoadMore query={query({ isFetchNextPageError: true, error })} />);
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Load more" })).toBeTruthy();
  });
});
