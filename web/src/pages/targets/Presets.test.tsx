import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { parsePreset, PRESET_FORMAT, slug } from "./presets";
import { TargetsPage } from "./TargetsPage";

const DEF = { name: "German dub", accept: [{ audio: { any_of: ["deu"] } }] };
const FILE = { format: PRESET_FORMAT, version: 1, targets: [DEF] };

const TARGET = { id: 5, name: "German dub", definition: DEF, updated_at: 1, used_by: [] };

describe("preset files", () => {
  it("reads a preset and says why another file is not one", () => {
    expect(parsePreset(JSON.stringify(FILE))).toEqual({ file: FILE });
    const error = (v: unknown) => ("error" in parsePreset(JSON.stringify(v)) ? "x" : "");
    expect(parsePreset("{nope")).toMatchObject({ error: expect.stringContaining("not JSON") });
    expect(parsePreset("[]")).toMatchObject({ error: expect.stringContaining("not a predatarr") });
    expect(error({ ...FILE, format: "other" })).toBe("x");
    expect(parsePreset(JSON.stringify({ ...FILE, version: 2 }))).toMatchObject({
      error: expect.stringContaining("another version"),
    });
    expect(error({ ...FILE, targets: [] })).toBe("x");
    expect(error({ ...FILE, targets: Array.from({ length: 21 }, () => DEF) })).toBe("x");
    expect(error({ ...FILE, targets: [{ name: "x" }] })).toBe("x");
    expect(error({ ...FILE, targets: [{ accept: [] }] })).toBe("x");
  });

  it("makes a file name from a target name", () => {
    expect(slug("German dub, 5.1!")).toBe("German-dub-5-1");
    expect(slug("../../etc")).toBe("etc");
    expect(slug("日本語")).toBe("target");
    expect(slug("a".repeat(100))).toHaveLength(48);
  });
});

function captureDownloads() {
  const blobs = new Map<string, Blob>();
  const create = vi.spyOn(URL, "createObjectURL").mockImplementation((b) => {
    const url = `blob:test/${blobs.size + 1}`;
    blobs.set(url, b as Blob);
    return url;
  });
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const saved: { name: string; blob: Blob | undefined }[] = [];
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    saved.push({ name: this.download, blob: blobs.get(this.getAttribute("href") ?? "") });
  });
  onTestFinished(() => {
    create.mockRestore();
    revoke.mockRestore();
    click.mockRestore();
  });
  return saved;
}

describe("Targets page presets", () => {
  it("saves one target, or all, as a preset file", async () => {
    const saved = captureDownloads();
    const api = mockApi({
      "GET /targets": { status: 200, body: [TARGET] },
      "GET /languages": { status: 200, body: [{ code: "deu", name: "German" }] },
      "GET /instances": { status: 200, body: [] },
      "GET /targets/export": { status: 200, body: FILE },
    });
    renderPage(<TargetsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Export" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]?.name).toBe("predatarr-preset-German-dub.json");
    const first = saved[0]?.blob;
    if (!first) throw new Error("nothing was saved");
    expect(JSON.parse(await first.text())).toEqual(FILE);
    expect(api.find("GET", "/targets/export")[0]?.url.searchParams.get("ids")).toBe("5");
    fireEvent.click(screen.getByRole("button", { name: "Export all" }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]?.name).toBe("predatarr-presets.json");
    expect(api.find("GET", "/targets/export")[1]?.url.searchParams.has("ids")).toBe(false);
  });

  it("imports a picked file after showing what is in it", async () => {
    const api = mockApi({
      "GET /targets": { status: 200, body: [TARGET] },
      "GET /languages": { status: 200, body: [] },
      "GET /instances": { status: 200, body: [] },
      "POST /targets/import": {
        status: 200,
        body: {
          imported: true,
          targets: [{ name: "German dub", id: 9, saved_as: "German dub (2)", error: null }],
        },
      },
    });
    renderPage(<TargetsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Import preset" }));
    const dialog = await screen.findByRole("dialog");
    const input = within(dialog).getByLabelText("Preset file") as HTMLInputElement;
    fireEvent.change(input, { target: { files: [new File([JSON.stringify(FILE)], "p.json")] } });
    expect(await within(dialog).findByText(/German dub — 1 alternative/)).toBeTruthy();
    expect(api.find("POST", "/targets/import")).toEqual([]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Import 1 target" }));
    await waitFor(() => expect(api.find("POST", "/targets/import")).toHaveLength(1));
    expect(api.find("POST", "/targets/import")[0]?.body).toEqual(FILE);
    expect(await within(dialog).findByText(/Imported\. Assign them/)).toBeTruthy();
    expect(within(dialog).getByRole("link", { name: "German dub (2)" })).toBeTruthy();
    expect(within(dialog).getByText(/the name “German dub” was taken/)).toBeTruthy();
  });

  it("refuses a file that is not a preset before sending anything, and shows what the server found", async () => {
    const api = mockApi({
      "GET /targets": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
      "GET /instances": { status: 200, body: [] },
      "POST /targets/import": {
        status: 200,
        body: {
          imported: false,
          targets: [
            {
              name: "German dub",
              id: null,
              saved_as: null,
              error: "min_resolution must be 480, 576, 720, 1080 or 2160.",
            },
          ],
        },
      },
    });
    renderPage(<TargetsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Import preset" }));
    const dialog = await screen.findByRole("dialog");
    const input = within(dialog).getByLabelText("Preset file") as HTMLInputElement;
    fireEvent.change(input, { target: { files: [new File(["{}"], "x.json")] } });
    expect(await within(dialog).findByText(/not a predatarr target preset/)).toBeTruthy();
    expect(
      (within(dialog).getByRole("button", { name: "Import" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(input, { target: { files: [new File([JSON.stringify(FILE)], "p.json")] } });
    fireEvent.click(await within(dialog).findByRole("button", { name: "Import 1 target" }));
    expect(await within(dialog).findByText(/Nothing was imported/)).toBeTruthy();
    expect(within(dialog).getByText(/min_resolution must be/)).toBeTruthy();
    expect(api.find("POST", "/targets/import")).toHaveLength(1);
  });
});
