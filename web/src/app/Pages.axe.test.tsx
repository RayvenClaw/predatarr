import { screen } from "@testing-library/react";
import { describe, it } from "vitest";
import { expectNoAxeViolations } from "../test/axe";
import { instance } from "../test/fixtures";
import { mockApi } from "../test/mockApi";
import { renderApp } from "../test/render";

const PAGES: [path: string, heading: string][] = [
  ["/instances", "Instances"],
  ["/targets", "Targets"],
  ["/activity", "Activity"],
  ["/logs", "Logs"],
  ["/indexers/filter", "Release filter"],
  ["/settings", "Settings"],
];

describe("pages with no data", () => {
  it.each(PAGES)("%s breaks no accessibility rule", async (path, heading) => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp(path);
    await screen.findByRole("heading", { level: 1, name: heading });
    await expectNoAxeViolations();
  });
});

describe("pages with an instance", () => {
  it.each([...PAGES, ["/instances/1", "Radarr"] as [string, string]])(
    "%s breaks no accessibility rule",
    async (path, heading) => {
      mockApi({
        "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
        "GET /instances": {
          status: 200,
          body: [
            instance({
              last_sync: { at: 1_700_000_000, ok: false, error: "instance_unreachable" },
            }),
          ],
        },
        "GET /instances/{id}": {
          status: 200,
          body: instance({
            last_sync: { at: 1_700_000_000, ok: false, error: "instance_unreachable" },
          }),
        },
        "GET /targets": { status: 200, body: [] },
        "GET /stats": { status: 200, body: [] },
      });
      renderApp(path);
      await screen.findByRole("heading", { level: 1, name: heading });
      await expectNoAxeViolations();
    },
  );
});
