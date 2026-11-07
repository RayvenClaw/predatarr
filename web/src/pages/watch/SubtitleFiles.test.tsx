import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { SubtitleFiles } from "./SubtitleFiles";

type FakeTrack = { kind: string; label: string; language: string; mode: string; addCue(): void };

afterEach(() => vi.unstubAllGlobals());

describe("saved subtitle files", () => {
  it("switches off only the removed file's track, not another of the same name", async () => {
    vi.stubGlobal(
      "VTTCue",
      class {
        constructor(
          public startTime: number,
          public endTime: number,
          public text: string,
        ) {}
      },
    );
    const saved = (id: number) => ({
      id,
      language: "eng",
      name: "English (added)",
      forced: false,
      cues: [{ start_ms: 1000, end_ms: 2000, text: `file ${id}` }],
    });
    const api = mockApi({
      "GET /stream/s1/saved-subtitles": { status: 200, body: { subtitles: [saved(1), saved(2)] } },
      "DELETE /stream/s1/saved-subtitles/1": { status: 204 },
    });
    const tracks: FakeTrack[] = [];
    const view = renderPage(
      <div>
        <video />
        <SubtitleFiles id="s1" libraryId={7} visible onOpenChange={() => {}} />
      </div>,
    );
    const video = view.container.querySelector("video") as HTMLVideoElement;
    Object.defineProperty(video, "textTracks", { get: () => tracks });
    video.addTextTrack = ((kind: string, label: string, language: string) => {
      const t: FakeTrack = { kind, label, language, mode: "hidden", addCue() {} };
      tracks.push(t);
      return t;
    }) as unknown as HTMLVideoElement["addTextTrack"];
    await waitFor(() => expect(tracks).toHaveLength(2));
    // The viewer picked the second one in the captions menu.
    (tracks[1] as FakeTrack).mode = "showing";
    fireEvent.click(screen.getByRole("button", { name: "Add subtitles" }));
    const remove = await screen.findAllByRole("menuitem", {
      name: "Remove saved: English (added)",
    });
    fireEvent.click(remove[0] as HTMLElement);
    await waitFor(() => expect(api.find("DELETE", "/stream/s1/saved-subtitles/1")).toHaveLength(1));
    await waitFor(() =>
      expect(screen.getAllByRole("menuitem", { name: /Remove saved/ })).toHaveLength(1),
    );
    expect(tracks.map((t) => t.mode)).toEqual(["disabled", "showing"]);
  });
});
