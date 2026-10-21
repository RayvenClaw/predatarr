import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../test/fixtures";
import { SyncProgress } from "./InstanceControls";

describe("sync progress", () => {
  it("groups the digits of large counts, like the item count beside it", () => {
    const base = instance();
    render(
      <SyncProgress
        inst={instance({
          run: { ...base.run, syncing: true, phase: "episodes", done: 4021, total: 12345 },
        })}
      />,
    );
    expect(screen.getByText("Fetching episodes · 4,021 / 12,345")).toBeTruthy();
  });
});
