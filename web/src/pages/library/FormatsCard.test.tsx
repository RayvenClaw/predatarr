import { useQueryClient } from "@tanstack/react-query";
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

/** Stands in for a library event refetching the card's answer. */
function Refetch() {
  const qc = useQueryClient();
  return <button onClick={() => void qc.invalidateQueries()}>Refetch</button>;
}

function openCard() {
  const details = screen.getByText("File formats").closest("details") as HTMLDetailsElement;
  details.open = true;
  fireEvent(details, new Event("toggle"));
}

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
    openCard();
    const codec = await screen.findByRole("region", { name: "Video codec" });
    expect(within(codec).getByText("HEVC").nextSibling).toBeTruthy();
    expect(within(codec).getByText("20")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "1" } });
    expect(
      within(await screen.findByRole("region", { name: "Video codec" })).getByText("4"),
    ).toBeTruthy();
    expect(api.find("GET", "/library/formats")).toHaveLength(1);
  });

  it("falls back to every instance when the chosen one is gone from the answer", async () => {
    let instances = [counts(1, "Radarr", 10, 4), counts(2, "Sonarr", 20, 16), counts(3, "X", 1, 0)];
    const api = mockApi({
      "GET /library/formats": () => ({
        status: 200,
        body: { total: counts(null, null, 31, 20), instances },
      }),
    });
    renderPage(
      <>
        <FormatsCard />
        <Refetch />
      </>,
    );
    openCard();
    await screen.findByRole("region", { name: "Video codec" });
    fireEvent.change(screen.getByLabelText("Instance"), { target: { value: "2" } });
    instances = instances.filter((i) => i.instance_id !== 2);
    fireEvent.click(screen.getByRole("button", { name: "Refetch" }));
    await expect.poll(() => api.find("GET", "/library/formats").length).toBe(2);
    const codec = await screen.findByRole("region", { name: "Video codec" });
    expect(within(codec).getByText("20")).toBeTruthy();
    expect((screen.getByLabelText("Instance") as HTMLSelectElement).value).toBe("");
  });
});
