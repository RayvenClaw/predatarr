import { QueryClient } from "@tanstack/react-query";
import { act, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useNavCounts } from "../app/navCounts";
import { connectEvents } from "../lib/events";
import { installEventSource, MockEventSource } from "../test/mockEventSource";
import { mockApi } from "../test/mockApi";
import { renderPage } from "../test/render";
import { syncAwareInterval, useInstances, useLanguages, useTargets } from "./queries";

function Readers() {
  useInstances();
  useTargets();
  useLanguages();
  useNavCounts();
  return null;
}

describe("shared queries", () => {
  it("cancel their requests once nothing on screen reads them any more", async () => {
    const seen: Request[] = [];
    vi.stubGlobal("fetch", (r: Request) => {
      seen.push(r);
      return new Promise<Response>(() => {});
    });
    const view = renderPage(<Readers />);
    const paths = ["/instances", "/targets", "/languages", "/stats", "/queue/pending"];
    const requests = () =>
      paths.map((p) => seen.find((r) => new URL(r.url).pathname.endsWith(`/api/v1${p}`)));
    await waitFor(() => expect(requests().every(Boolean)).toBe(true));
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => false));
    view.unmount();
    expect(requests().map((r) => r?.signal.aborted)).toEqual(paths.map(() => true));
  });

  it("poll the instances faster as soon as the live stream drops", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    installEventSource();
    const api = mockApi({ "GET /instances": { status: 200, body: [] } });
    const stop = connectEvents(new QueryClient());
    act(() => MockEventSource.latest().open());
    function Poller() {
      useInstances({ poll: true });
      return null;
    }
    renderPage(<Poller />);
    await waitFor(() => expect(api.find("GET", "/instances")).toHaveLength(1));
    // Live: events drive updates, the poll is a slow safety net.
    await act(() => vi.advanceTimersByTimeAsync(11_000));
    expect(api.find("GET", "/instances")).toHaveLength(1);
    act(() => MockEventSource.latest().fail());
    await act(() => vi.advanceTimersByTimeAsync(11_000));
    expect(api.find("GET", "/instances").length).toBeGreaterThan(1);
    stop();
  });
});

describe("the instance list's poll", () => {
  it("leaves a sync to the live events, and speeds up only without them", () => {
    const syncing = [{ run: { syncing: true } }] as Parameters<typeof syncAwareInterval>[0];
    expect(syncAwareInterval(syncing, true)).toBe(60_000);
    expect(syncAwareInterval([], true)).toBe(60_000);
    expect(syncAwareInterval(syncing, false)).toBe(1_000);
    expect(syncAwareInterval([], false)).toBe(10_000);
  });
});
