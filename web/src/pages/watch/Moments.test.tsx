import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { makeQueryClient } from "../../app/App";
import { apiError, mockApi, type Reply } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { BarProvider } from "./BarControls";
import { momentNear, pinAt, useMomentJump, type Moment } from "./moments";
import { Moments } from "./Moments";
import type { StreamInfo } from "./stream";

const m = (id: number, seconds: number, note = ""): Moment => ({ id, at_ms: seconds * 1000, note });

describe("pins on the seek bar", () => {
  it("stand where the moment is, inside the bar", () => {
    expect(pinAt(m(1, 30), 120)).toBe(25);
    expect(pinAt(m(1, 121), 120)).toBe(100);
  });
  it("are meant by a pointer in reach, the nearest first", () => {
    const list = [m(1, 50), m(2, 51)];
    expect(momentNear(list, 100, 500, 1000)?.id).toBe(1);
    expect(momentNear(list, 100, 506, 1000)?.id).toBe(2);
    expect(momentNear(list, 100, 519, 1000)).toBeUndefined();
  });
});

function setup(libraryId: number | null, saved: Moment[] = [], more: Record<string, Reply> = {}) {
  const api = mockApi({
    "GET /stream/{id}/moments": { status: 200, body: saved },
    "POST /stream/{id}/save": { status: 201, body: { id: 9 } },
    "POST /stream/{id}/moments": (call) => ({
      status: 201,
      body: { id: 50, ...(call.body as object) },
    }),
    "PATCH /moments/{id}": { status: 204 },
    "DELETE /moments/{id}": { status: 204 },
    ...more,
  });
  const seek = vi.fn();
  const opened = vi.fn();
  render(
    <QueryClientProvider client={makeQueryClient()}>
      {/* The parts of the skin the pins and the note go into. */}
      <div>
        <div className="media-time-slider" data-testid="bar">
          <div className="media-time-slider-preview-content">0:42</div>
        </div>
        <BarProvider visible>
          <Moments
            id="s1"
            video="key"
            libraryId={libraryId}
            at={65.4}
            duration={600}
            onSeek={seek}
            onOpenChange={opened}
          />
        </BarProvider>
      </div>
    </QueryClientProvider>,
  );
  const open = async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Moments" }));
    return screen.getByRole("dialog", { name: "Moments" });
  };
  return { api, seek, opened, open };
}

const pins = () => [...screen.getByTestId("bar").querySelectorAll<HTMLElement>("[data-near]")];

describe("moments in the player", () => {
  it("saves the spot that played when it was opened, a little earlier, with a note", async () => {
    const { api, open, opened } = setup(7);
    const box = await open();
    expect(opened).toHaveBeenLastCalledWith(true);
    fireEvent.click(within(box).getByRole("button", { name: "5 seconds earlier" }));
    expect(within(box).getByLabelText("Time").textContent).toBe("1:00");
    fireEvent.change(within(box).getByLabelText("Note"), { target: { value: " The twist " } });
    fireEvent.click(within(box).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Moment saved at 1:00")).toBeTruthy();
    expect(api.find("POST", "/stream/s1/moments")[0]?.body).toEqual({
      at_ms: 60_400,
      note: "The twist",
    });
    expect(api.find("POST", "/stream/s1/save")).toHaveLength(0);
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => expect(pins()).toHaveLength(1));
  });

  it("saves the release first when it is not in the library", async () => {
    const { api, open } = setup(null);
    const box = await open();
    expect(within(box).getByText(/also saves the release to your NZB library/)).toBeTruthy();
    fireEvent.click(within(box).getByRole("button", { name: "Save" }));
    await screen.findByText(/^Moment saved/);
    expect(api.calls.filter((c) => c.method === "POST").map((c) => c.path)).toEqual([
      "/stream/s1/save",
      "/stream/s1/moments",
    ]);
  });

  it("keeps the note and says why when saving fails", async () => {
    const { open } = setup(7, [], {
      "POST /stream/{id}/moments": {
        status: 409,
        body: apiError("moments_full", "You have 1000 moments: delete some first."),
      },
    });
    const box = await open();
    fireEvent.change(within(box).getByLabelText("Note"), { target: { value: "Keep me" } });
    fireEvent.click(within(box).getByRole("button", { name: "Save" }));
    expect((await within(box).findByRole("alert")).textContent).toMatch(/You have 1000 moments/);
    expect(within(box).getByLabelText<HTMLInputElement>("Note").value).toBe("Keep me");
  });

  it("lists, goes to, renames and deletes; a note is text, not markup", async () => {
    const { api, open, seek } = setup(7, [m(1, 60, "<b>One</b>"), m(2, 300)]);
    await waitFor(() => expect(pins().map((p) => p.style.left)).toEqual(["10%", "50%"]));
    let box = await open();
    fireEvent.click(within(box).getByRole("button", { name: "1:00 <b>One</b>" }));
    expect(seek).toHaveBeenCalledWith(60);
    expect(screen.queryByRole("dialog")).toBeNull();

    box = await open();
    fireEvent.click(within(box).getByRole("button", { name: "Change the note at 5:00" }));
    fireEvent.change(within(box).getByLabelText("Note at 5:00"), { target: { value: "Two" } });
    const form = within(box).getByLabelText("Note at 5:00").closest("form");
    if (form) fireEvent.submit(form);
    expect(await within(box).findByRole("button", { name: "5:00 Two" })).toBeTruthy();
    expect(api.find("PATCH", "/moments/2")[0]?.body).toEqual({ note: "Two" });

    fireEvent.click(within(box).getByRole("button", { name: "Delete the moment at 1:00" }));
    expect(api.find("DELETE", "/moments/1")).toHaveLength(0);
    fireEvent.click(within(box).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(pins()).toHaveLength(1));
    expect(api.find("DELETE", "/moments/1")).toHaveLength(1);
  });

  it("shows the note over the pointer; a press by the pin goes to its exact spot, a drag does not", async () => {
    const { seek } = setup(7, [m(1, 300, "Halfway")]);
    await waitFor(() => expect(pins()).toHaveLength(1));
    const bar = screen.getByTestId("bar");
    bar.getBoundingClientRect = () => ({ left: 0, width: 1000 }) as DOMRect;
    const at = (type: string, x: number) =>
      fireEvent(bar, new MouseEvent(type, { clientX: x, bubbles: true }));
    at("pointermove", 200);
    expect(bar.textContent).toBe("0:42");
    at("pointermove", 505);
    expect(bar.textContent).toBe("Halfway0:42");
    expect(pins()[0]?.dataset.near).toBe("true");
    at("pointerdown", 505);
    at("pointerup", 505);
    await waitFor(() => expect(seek).toHaveBeenCalledExactlyOnceWith(300));
    // Dragged from elsewhere onto the pin: the bar's own seek stands.
    at("pointerdown", 400);
    at("pointermove", 450);
    at("pointerup", 500);
    await new Promise((done) => setTimeout(done, 20));
    expect(seek).toHaveBeenCalledTimes(1);
  });
});

function Jump({ info }: { info: StreamInfo }) {
  const j = useMomentJump(info);
  return <p>{`${j.at} ${j.waiting} ${j.lost}`}</p>;
}
const playing = (key: string) =>
  ({ id: "s1", phase: "ready", ready: { resume_key: key } }) as unknown as StreamInfo;

describe("the way to a moment", () => {
  const place = { library_id: 7, at_ms: 90_500, resume_key: "e2", only_video: false };
  const files = {
    entries: [
      { id: 0, kind: "video", resume_key: "e1" },
      { id: 3, kind: "video", resume_key: "e2" },
    ],
  };
  const go = (key: string, routes: Record<string, Reply>) => {
    const api = mockApi({
      "POST /stream/{id}/browse": { status: 200, body: {} },
      "GET /stream/{id}/files": { status: 200, body: files },
      "POST /stream/{id}/files/{n}/play": { status: 200, body: {} },
      ...routes,
    });
    renderPage(<Jump info={playing(key)} />, { path: "/watch/library/7?from=moments&moment=5" });
    return api;
  };

  it("starts there when its video plays, and forgets it in the address", async () => {
    go("e2", { "GET /moments/{id}": { status: 200, body: place } });
    await waitFor(() => expect(currentLocation()).toBe("/watch/library/7?from=moments"));
  });

  it("plays the moment's episode of a pack, once", async () => {
    const api = go("e1", { "GET /moments/{id}": { status: 200, body: place } });
    await waitFor(() => expect(api.find("POST", "/stream/s1/files/3/play")).toHaveLength(1));
    expect(api.find("POST", "/stream/s1/browse")).toHaveLength(1);
  });

  it("lets the film play when the moment or its episode is gone", async () => {
    go("e1", {});
    expect(await screen.findByText("null false true")).toBeTruthy();
  });
});
