import { screen } from "@testing-library/react";
import { describe, it } from "vitest";
import { mockApi } from "../test/mockApi";
import { expectNoAxeViolations } from "../test/axe";
import { renderApp } from "../test/render";

describe("the app shell", () => {
  it("breaks no accessibility rule on the dashboard", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Dashboard" });
    await expectNoAxeViolations();
  });
});
