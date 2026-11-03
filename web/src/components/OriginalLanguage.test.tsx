import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../test/mockApi";
import { renderPage } from "../test/render";
import { OriginalLanguage } from "./OriginalLanguage";

const LANGUAGES = [
  { code: "fra", name: "French" },
  { code: "jpn", name: "Japanese" },
];

describe("OriginalLanguage", () => {
  it("sets a language for the whole series from an episode", async () => {
    const api = mockApi({
      "GET /languages": { status: 200, body: LANGUAGES },
      "PUT /items/{id}/original-language": (c) => ({
        status: 200,
        body: { language: (c.body as { language: string }).language, scope: "series" },
      }),
    });
    renderPage(<OriginalLanguage target={{ item: 7 }} override={null} series />);
    fireEvent.click(screen.getByRole("button", { name: "Correct it" }));
    const select = screen.getByLabelText("Original language for the whole series");
    await screen.findByRole("option", { name: "Japanese" });
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(select, { target: { value: "jpn" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/items/7/original-language")).toHaveLength(1));
    expect(api.find("PUT", "/items/7/original-language")[0]?.body).toEqual({ language: "jpn" });
    expect(await screen.findByRole("button", { name: "Correct it" })).toBeTruthy();
  });

  it("goes back to what the *arr reports for a title", async () => {
    const api = mockApi({
      "GET /languages": { status: 200, body: LANGUAGES },
      "PUT /library/{id}/original-language": {
        status: 200,
        body: { language: null, scope: "movie" },
      },
    });
    renderPage(<OriginalLanguage target={{ title: 3 }} override="fra" series={false} />);
    expect(await screen.findByText("Set here: French, for this movie.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Use the *arr's" }));
    await waitFor(() => expect(api.find("PUT", "/library/3/original-language")).toHaveLength(1));
    expect(api.find("PUT", "/library/3/original-language")[0]?.body).toEqual({ language: null });
  });
});
