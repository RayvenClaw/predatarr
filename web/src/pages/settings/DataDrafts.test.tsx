import { useQueryClient } from "@tanstack/react-query";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { RetentionCard } from "./RetentionCard";
import { SnapshotScheduleCard } from "./SnapshotScheduleCard";

const RETENTION = {
  request_log_days: 30,
  arr_request_days: 7,
  indexer_stats_days: 90,
  filter_stats_days: 90,
  history_days: 365,
  outcome_days: 730,
  hunt_days: 90,
  queue_action_days: 90,
  audit_days: null,
  log_days: 14,
};

const schedule = (keep_count: number) => ({
  dir: "/data/snapshots",
  running: false,
  settings: {
    enabled: true,
    cron: "17 3 * * *",
    time_zone: "",
    utc_offset: 0,
    keep_count,
    keep_days: null,
  },
  snapshots: [],
});

/** What a restore does on the Data page: every query is read again. */
function Refetch() {
  const qc = useQueryClient();
  return (
    <button type="button" onClick={() => void qc.invalidateQueries()}>
      Refetch
    </button>
  );
}

describe("Data settings forms", () => {
  it("follow new server values while unedited, so a save cannot undo a restore", async () => {
    let logDays = 14;
    let keep = 5;
    const api = mockApi({
      "GET /retention": () => ({ status: 200, body: { ...RETENTION, log_days: logDays } }),
      "PUT /retention": (c) => ({ status: 200, body: { settings: c.body, removed: 0 } }),
      "GET /backup/schedule": () => ({ status: 200, body: schedule(keep) }),
    });
    renderPage(
      <>
        <Refetch />
        <RetentionCard />
        <SnapshotScheduleCard />
      </>,
    );
    const logs = await screen.findByLabelText("Stored warnings and errors (days)");
    const kept = await screen.findByLabelText("Keep at most (snapshots)");
    expect((logs as HTMLInputElement).value).toBe("14");
    expect((kept as HTMLInputElement).value).toBe("5");

    logDays = 30;
    keep = 9;
    fireEvent.click(screen.getByRole("button", { name: "Refetch" }));
    await waitFor(() => expect((logs as HTMLInputElement).value).toBe("30"));
    await waitFor(() => expect((kept as HTMLInputElement).value).toBe("9"));

    fireEvent.click(screen.getByRole("button", { name: "Save retention" }));
    await waitFor(() => expect(api.calls.some((c) => c.method === "PUT")).toBe(true));
    const put = api.calls.find((c) => c.method === "PUT");
    expect(put?.body).toMatchObject({ log_days: 30 });
  });

  it("keep what the user typed when the server data changes", async () => {
    let logDays = 14;
    const api = mockApi({
      "GET /retention": () => ({ status: 200, body: { ...RETENTION, log_days: logDays } }),
    });
    renderPage(
      <>
        <Refetch />
        <RetentionCard />
      </>,
    );
    const logs = (await screen.findByLabelText(
      "Stored warnings and errors (days)",
    )) as HTMLInputElement;
    fireEvent.change(logs, { target: { value: "60" } });
    logDays = 30;
    fireEvent.click(screen.getByRole("button", { name: "Refetch" }));
    await waitFor(() => expect(api.calls.filter((c) => c.path === "/retention")).toHaveLength(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(logs.value).toBe("60");
  });
});
