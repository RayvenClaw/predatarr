import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { FormatsCard } from "./FormatsCard";

const counts = (id: number | null, name: string | null, files: number, hevc: number) => ({
  instance_id: id,
  instance_name: name,
  files,
  video_codec: [
    { value: "HEVC", count: hevc },
    { value: "H.264", count: files - hevc },
  ],
  hdr: [{ value: "SDR", count: files }],
  resolution: [
    { value: "2160p", count: hevc },
    { value: "1080p", count: files - hevc },
  ],
  audio_codec: [{ value: "E-AC-3", count: files }],
  container: [{ value: "MKV", count: files }],
});

describe("FormatsCard", () => {
  it("asks only once opened and counts per instance", async () => {
    const api = mockApi({
      "GET /library/formats": {
        status: 200,
        body: {
          total: counts(null, null, 30, 20),
          instances: [counts(1, "Radarr", 10, 4), counts(2, "Sonarr", 20, 16)],
        },
      },
    });
    renderPage(<FormatsCard />);
    expect(api.find("GET", "/library/formats")).toHaveLength(0);
    const summary = screen.getByText("File formats");
    const details = summary.closest("details") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    const codec = await screen.findByRole("region", { name: "Video codec" });
    expect(within(codec).getByText("HEVC").nextSibling).toBeTruthy();
    expect(within(codec).getByText("20")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "1" } });
    expect(
      within(await screen.findByRole("region", { name: "Video codec" })).getByText("4"),
    ).toBeTruthy();
    expect(api.find("GET", "/library/formats")).toHaveLength(1);
  });
});
