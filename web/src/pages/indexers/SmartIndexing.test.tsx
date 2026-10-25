import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { SmartIndexingPage } from "./SmartIndexingPage";

describe("Smart indexing flow", () => {
  it("lists the stages in order, all working, with links to their pages", () => {
    mockApi({});
    renderPage(<SmartIndexingPage />);
    const stages = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(stages.map((t) => t?.replace(/ (Working|Planned)$/, ""))).toEqual([
      "1. Request from Radarr or Sonarr",
      "2. Cache",
      "3. Indexer call, limits and health",
      "4. Enrich with language titles",
      "5. Filter per instance",
      "6. Answer",
    ]);
    expect(stages.every((t) => t?.endsWith("Working"))).toBe(true);
    const href = (name: string) => screen.getByRole("link", { name }).getAttribute("href");
    expect(href("Cache and health")).toBe("/indexers/cache");
    expect(href("Language titles")).toBe("/titles");
    expect(href("Release filter")).toBe("/indexers/filter");
    expect(href("Answer statistics")).toBe("/smart-indexing/stats");
  });
});
