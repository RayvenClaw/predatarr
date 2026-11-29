import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../test/fixtures";
import { mockApi } from "../test/mockApi";
import { expectNoAxeViolations } from "../test/axe";
import { renderApp } from "../test/render";

const ME = { kind: "user", name: "admin" };

describe("the shell's connection line", () => {
  it("says in words and an icon that every instance is connected, and links to Instances", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": {
        status: 200,
        body: [instance({ last_sync: { at: 1_700_000_000, ok: true } })],
      },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    const link = await screen.findByRole("link", { name: /Connections: Connected/ });
    expect(link.getAttribute("href")).toBe("/instances");
    expect(link.querySelector("svg[aria-hidden='true']")).not.toBeNull();
    await expectNoAxeViolations();
  });

  it("names what needs attention when a sync failed", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": {
        status: 200,
        body: [instance({ last_sync: { at: 1_700_000_000, ok: false, error: "unreachable" } })],
      },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    expect(await screen.findByRole("link", { name: /1 of 1 need attention/ })).toBeTruthy();
  });

  it("shows no line without instances", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: ME },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Dashboard" });
    expect(screen.queryByRole("link", { name: /^Connections:/ })).toBeNull();
  });
});
