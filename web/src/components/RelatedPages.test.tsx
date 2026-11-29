import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { expectNoAxeViolations } from "../test/axe";
import { renderPage } from "../test/render";
import { RelatedPages } from "./RelatedPages";

describe("RelatedPages", () => {
  it("links to the other three places that answer what happened, not to the current one", async () => {
    renderPage(<RelatedPages current="/history" />);
    const nav = screen.getByRole("navigation", { name: "Related pages" });
    const links = within(nav).getAllByRole("link");
    expect(links.map((a) => [a.textContent, a.getAttribute("href")])).toEqual([
      ["Activity", "/activity"],
      ["Request log", "/indexers/requests"],
      ["Logs", "/logs"],
    ]);
    await expectNoAxeViolations();
  });
});
