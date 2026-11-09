import { useQueryClient } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { keys, useInstances } from "../api/queries";
import { formatDateTime } from "../lib/format";
import { instance } from "../test/fixtures";
import { apiError, mockApi } from "../test/mockApi";
import { renderPage } from "../test/render";
import { InstanceAlerts, InstanceButtons, SyncProgress, SyncSummary } from "./InstanceControls";

/** Holds `method path` requests until the returned function is called. */
function hold(api: ReturnType<typeof mockApi>, method: string, path: string) {
  let release = () => {};
  const gate = new Promise<void>((r) => {
    release = r;
  });
  const answer = api.fetch.getMockImplementation();
  if (!answer) throw new Error("mockApi has no fetch implementation");
  api.fetch.mockImplementation(async (input: Request | string, init?: RequestInit) => {
    const req = input instanceof Request ? input : new Request(input, init);
    if (req.method === method && new URL(req.url).pathname.endsWith(`/api/v1${path}`)) await gate;
    return answer(req);
  });
  return () => release();
}

/** The controls fed from the instance list, as the cards feed them, so a refetch reaches them. */
function Card() {
  const inst = useInstances().data?.[0];
  return inst ? (
    <>
      <InstanceButtons inst={inst} />
      <SyncProgress inst={inst} />
    </>
  ) : null;
}

/** Refetches the instance list, as a live event or another tab's change would. */
function Refresh() {
  const qc = useQueryClient();
  return (
    <button type="button" onClick={() => void qc.invalidateQueries({ queryKey: keys.instances })}>
      Refresh
    </button>
  );
}

describe("a disabled instance", () => {
  it("says so in words, not as paused", () => {
    const inst = instance({ enabled: false });
    render(
      <MemoryRouter>
        <InstanceAlerts inst={inst} />
        <SyncSummary inst={inst} />
      </MemoryRouter>,
    );
    expect(screen.getByText(/^Disabled: predatarr ignores this instance/)).toBeTruthy();
    expect(screen.getByText("disabled")).toBeTruthy();
    expect(screen.queryByText("paused")).toBeNull();
  });
});

describe("hunt now", () => {
  it("is off, and says why, while hunting is off in the instance's settings", async () => {
    const base = instance();
    const inst = { ...base, settings: { ...base.settings, hunting_enabled: false } };
    mockApi({ "GET /instances": { status: 200, body: [inst] } });
    renderPage(<Card />);
    const hunt = await screen.findByRole<HTMLButtonElement>("button", { name: /Hunt now/ });
    expect(hunt.disabled).toBe(true);
    expect(screen.getByText("Hunting is off in this instance's Settings.")).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: /Sync now/ }).disabled).toBe(
      false,
    );
  });
});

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

describe("sync summary", () => {
  it("says a sync failed without the raw error code the alert above explains", () => {
    const base = instance();
    render(
      <SyncSummary
        inst={instance({
          last_sync: {
            ...base.last_sync,
            at: 1_700_000_000,
            ok: false,
            error: "instance_unreachable",
          },
        })}
      />,
    );
    expect(screen.getByText(/· failed$/)).toBeTruthy();
    expect(document.body.textContent).not.toContain("instance_unreachable");
  });

  it("gives the exact times behind the relative ones", () => {
    const base = instance();
    const { container } = render(
      <SyncSummary inst={instance({ run: { ...base.run, next_sync_at: 1_700_003_600 } })} />,
    );
    const times = [...container.querySelectorAll("time")];
    expect(times.map((t) => t.title)).toEqual([
      formatDateTime(1_700_000_000),
      formatDateTime(1_700_003_600),
    ]);
  });
});

describe("instance buttons", () => {
  it("leaves the decorative glyphs out of the button names", () => {
    mockApi({});
    renderPage(<InstanceButtons inst={instance()} />);
    expect(screen.getByRole("button", { name: "Sync now" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hunt now" })).toBeTruthy();
  });

  it("shows only the latest action's result, visibly", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "POST /instances/1/hunt": {
        status: 409,
        body: apiError("instance_paused", "Resume or enable the instance first."),
      },
      "POST /instances/1/sync": { status: 202 },
    });
    renderPage(<InstanceButtons inst={instance({ id: 1, name: "Movies" })} />);

    fireEvent.click(screen.getByRole("button", { name: /Hunt now/ }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Resume or enable the instance first.",
    );

    fireEvent.click(screen.getByRole("button", { name: /Sync now/ }));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe("Sync of Movies started."),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("status").className).not.toContain("visually-hidden");
  });

  it("keeps Sync now focused while the sync it started runs", async () => {
    let syncing = false;
    mockApi({
      "GET /instances": () => {
        const base = instance({ id: 1, name: "Movies" });
        return { status: 200, body: [{ ...base, run: { ...base.run, syncing } }] };
      },
      "POST /instances/1/sync": () => {
        syncing = true;
        return { status: 202 };
      },
    });
    renderPage(<Card />);
    const button = await screen.findByRole<HTMLButtonElement>("button", { name: "Sync now" });
    button.focus();
    fireEvent.click(button);
    // The refetch after the 202 reports the sync running.
    await screen.findByRole("progressbar", { name: "Sync progress for Movies" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-busy")).toBe("true");
    expect(document.activeElement).toBe(button);
    // One busy sign: the spinner replaces the ↻ icon instead of spinning beside it.
    expect(button.textContent).not.toContain("↻");
  });

  it("hands focus to Resume when a refusal shows the instance paused", async () => {
    // Paused elsewhere: the card still offers Hunt now until the refusal's refetch.
    let paused: string | null = null;
    mockApi({
      "GET /instances": () => ({
        status: 200,
        body: [instance({ id: 1, name: "Movies", paused_reason: paused })],
      }),
      "POST /instances/1/hunt": () => {
        paused = "user";
        return {
          status: 409,
          body: apiError("instance_paused", "Resume or enable the instance first."),
        };
      },
    });
    renderPage(<Card />);
    const hunt = await screen.findByRole<HTMLButtonElement>("button", { name: "Hunt now" });
    hunt.focus();
    fireEvent.click(hunt);
    const resume = await screen.findByRole("button", { name: "Resume" });
    expect(hunt.disabled).toBe(true);
    expect(document.activeElement).toBe(resume);
    expect(screen.getByRole("alert").textContent).toContain("Resume or enable the instance first.");
  });

  it("leaves focus elsewhere alone when the instance turns paused", async () => {
    let paused: string | null = null;
    mockApi({
      "GET /instances": () => ({
        status: 200,
        body: [instance({ id: 1, name: "Movies", paused_reason: paused })],
      }),
    });
    renderPage(
      <>
        <Refresh />
        <Card />
      </>,
    );
    await screen.findByRole("button", { name: "Pause" });
    const refresh = screen.getByRole("button", { name: "Refresh" });
    refresh.focus();
    paused = "user";
    fireEvent.click(refresh);
    await screen.findByRole("button", { name: "Resume" });
    expect(document.activeElement).toBe(refresh);
  });

  it("clears the last result when the next action starts, so a repeat is announced again", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "POST /instances/1/sync": { status: 202 },
    });
    renderPage(<InstanceButtons inst={instance({ id: 1, name: "Movies" })} />);
    const status = screen.getByRole("status");

    fireEvent.click(screen.getByRole("button", { name: /Sync now/ }));
    await waitFor(() => expect(status.textContent).toBe("Sync of Movies started."));

    const release = hold(api, "POST", "/instances/1/sync");
    fireEvent.click(screen.getByRole("button", { name: /Sync now/ }));
    await waitFor(() => expect(status.textContent).toBe(""));
    release();
    await waitFor(() => expect(status.textContent).toBe("Sync of Movies started."));
    expect(api.find("POST", "/instances/1/sync")).toHaveLength(2);
  });
});

describe("an instance paused for a refused key", () => {
  it("says when the stored key is tried again", () => {
    const at = Math.floor(Date.now() / 1000) + 2 * 3600;
    render(
      <MemoryRouter>
        <InstanceAlerts inst={instance({ paused_reason: "auth_failed", auth_retry_at: at })} />
      </MemoryRouter>,
    );
    expect(screen.getByRole("alert").textContent).toMatch(/The stored key is tried again in 2/);
    expect(screen.getByRole("alert").textContent).toContain(formatDateTime(at));
  });

  it("says soon before the first try is set", () => {
    render(
      <MemoryRouter>
        <InstanceAlerts inst={instance({ paused_reason: "auth_failed" })} />
      </MemoryRouter>,
    );
    expect(screen.getByRole("alert").textContent).toContain("The stored key is tried again soon");
  });
});

describe("a library answer held for lost files", () => {
  it("says files went missing at once, not that items are fewer", () => {
    const base = instance();
    const inst = instance({
      last_sync: {
        ...base.last_sync,
        report: {
          items: 30,
          skipped: 0,
          extras_fetched: 0,
          extras_failed: 0,
          failed_series: 0,
          duration_ms: 5,
          version: "5.0",
          held: { returned: 30, stored: 30, lost_files: 30 },
        },
      },
    });
    renderPage(<InstanceAlerts inst={inst} />);
    expect(screen.getByText(/reported 30 files missing at once/)).toBeTruthy();
    expect(screen.queryByText(/returned 30 items/)).toBeNull();
  });
});
