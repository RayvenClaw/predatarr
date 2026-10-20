import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { fromDef, GERMAN_HOUSEHOLD, toDef, validate } from "./model";
import { instance } from "../../test/fixtures";
import { TargetEditorPage } from "./TargetEditorPage";
import { TargetsPage } from "./TargetsPage";

const LANGUAGES = [
  { code: "deu", name: "German" },
  { code: "eng", name: "English" },
  { code: "jpn", name: "Japanese" },
];

const PREVIEW = {
  total: 12,
  statuses: [
    { key: "ok", count: 9 },
    { key: "violation", count: 3 },
  ],
  kinds: [{ key: "subtitle", count: 3 }],
  samples: [
    {
      item_id: 4,
      instance_id: 1,
      title: "Heat",
      status: "violation",
      kinds: ["subtitle"],
      audio: ["eng"],
      subtitles: [],
    },
  ],
};

function routes(extra: Record<string, (c: Call) => { status: number; body?: unknown }> = {}) {
  return mockApi({
    "GET /languages": { status: 200, body: LANGUAGES },
    "GET /instances": { status: 200, body: [] },
    "POST /targets/preview": { status: 200, body: PREVIEW },
    "POST /targets": (c) => ({
      status: 201,
      body: { id: 5, name: "x", definition: c.body, updated_at: 1, used_by: [] },
    }),
    "GET /targets/{id}": {
      status: 200,
      body: { id: 5, name: "x", definition: GERMAN_HOUSEHOLD, updated_at: 1, used_by: [] },
    },
    ...extra,
  });
}

const renderNew = () =>
  renderPage(<TargetEditorPage />, { path: "/targets/new", route: "/targets/:id" });

function alternative(n: number) {
  return screen.getByRole("region", { name: `Alternative ${n}` });
}

function pickLanguage(scope: HTMLElement, label: string, query: string, option: string) {
  const input = within(scope).getByRole("combobox", { name: label });
  fireEvent.focus(input);
  fireEvent.change(input, { target: { value: query } });
  const listbox = within(scope).getByRole("listbox", { name: label });
  fireEvent.click(within(listbox).getByRole("option", { name: new RegExp(option) }));
}

describe("target model", () => {
  it("round-trips the SPEC §4.1 example", () => {
    expect(toDef(fromDef(GERMAN_HOUSEHOLD))).toEqual(GERMAN_HOUSEHOLD);
  });

  it("keeps upgrade_until only while a later alternative is left to fall back on", () => {
    const def = { ...GERMAN_HOUSEHOLD, upgrade_until: 1 };
    const m = fromDef(def);
    expect(toDef(m)).toEqual(def);
    m.alternatives.pop();
    expect(toDef(m)).toEqual({ ...GERMAN_HOUSEHOLD, accept: GERMAN_HOUSEHOLD.accept.slice(0, 1) });
  });

  it("reports the server's schema limits", () => {
    const m = fromDef(GERMAN_HOUSEHOLD);
    const [a, b] = m.alternatives;
    if (!a || !b) throw new Error("two alternatives expected");
    m.name = " ";
    a.audio.langs = [];
    b.audio.enabled = false;
    b.subtitles.enabled = false;
    const p = validate(m);
    expect(p.name).toBe("Enter a name.");
    expect(p.alts).toEqual([
      "Pick at least one audio language.",
      "Require audio, subtitles, or both in this alternative.",
    ]);
  });
});

describe("target builder", () => {
  it("seeds a new target with the German household example", async () => {
    const api = routes();
    renderNew();
    expect(await screen.findByDisplayValue("German household")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(api.find("POST", "/targets")).toHaveLength(1));
    expect(api.find("POST", "/targets")[0]?.body).toEqual(GERMAN_HOUSEHOLD);
  });

  it("keeps the saved confirmation after creating moves to /targets/:id", async () => {
    routes();
    renderNew();
    expect(await screen.findByDisplayValue("German household")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    expect(await screen.findByText('Saved "x".')).toBeTruthy();
    // The editor at /targets/5 may render a moment later on a busy machine; the note must still
    // be there once it has.
    expect(await screen.findByRole("button", { name: "Save target" })).toBeTruthy();
    await new Promise((r) => setTimeout(r, 100));
    expect(screen.getByText('Saved "x".')).toBeTruthy();
  });

  it("builds the definition from alternatives, modes, $original and subtitle options", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    await waitFor(() => expect(within(alternative(1)).getByText("German")).toBeTruthy());

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Custom" } });
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 2" }));

    const alt1 = alternative(1);
    fireEvent.click(within(alt1).getByLabelText("All of"));
    pickLanguage(alt1, "Audio languages", "eng", "English");

    fireEvent.click(screen.getByRole("button", { name: "+ Add alternative" }));
    const alt2 = alternative(2);
    fireEvent.click(within(alt2).getByLabelText("Require audio"));
    fireEvent.click(within(alt2).getByLabelText("Require subtitles"));
    pickLanguage(alt2, "Subtitles languages", "orig", "Original language");
    fireEvent.change(within(alt2).getByLabelText("Source"), { target: { value: "embedded" } });
    fireEvent.change(within(alt2).getByLabelText("Forced subtitles"), {
      target: { value: "include" },
    });
    fireEvent.change(within(alt2).getByLabelText("SDH subtitles"), {
      target: { value: "exclude" },
    });

    fireEvent.click(screen.getByLabelText("Use the *arr's cutoff"));
    fireEvent.change(screen.getByLabelText("Minimum resolution"), { target: { value: "1080" } });
    fireEvent.change(screen.getByLabelText("Undetermined audio"), {
      target: { value: "assume_original" },
    });

    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(api.find("POST", "/targets")).toHaveLength(1));
    expect(api.find("POST", "/targets")[0]?.body).toEqual({
      name: "Custom",
      accept: [
        { audio: { all_of: ["deu", "eng"] } },
        {
          subtitles: {
            any_of: ["$original"],
            source: "embedded",
            forced: "include",
            sdh: "exclude",
          },
        },
      ],
      quality: { use_arr_cutoff: false, min_resolution: 1080 },
      undetermined_audio: "assume_original",
    });
  });

  it("sets which alternatives the hunt keeps searching for", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    const until = screen.getByLabelText("Keep hunting until");
    expect((until as HTMLSelectElement).value).toBe("");
    fireEvent.change(until, { target: { value: "1" } });
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(api.find("POST", "/targets")).toHaveLength(1));
    expect(api.find("POST", "/targets")[0]?.body).toEqual({
      ...GERMAN_HOUSEHOLD,
      upgrade_until: 1,
    });

    // With a single alternative there is nothing to fall back on.
    expect(await screen.findByRole("button", { name: "Save target" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 2" }));
    expect(screen.queryByLabelText("Keep hunting until")).toBeNull();
  });

  it("operates the language picker from the keyboard", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    const alt1 = alternative(1);
    await waitFor(() => expect(within(alt1).getByText("German")).toBeTruthy());
    const input = within(alt1).getByRole("combobox", { name: "Audio languages" });
    fireEvent.focus(input);
    expect(input.getAttribute("aria-expanded")).toBe("true");
    fireEvent.change(input, { target: { value: "ja" } });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    const active = input.getAttribute("aria-activedescendant");
    expect(active && document.getElementById(active)?.textContent).toContain("Japanese");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(within(alt1).getByRole("button", { name: "Remove Japanese" })).toBeTruthy();
    fireEvent.keyDown(input, { key: "Backspace" });
    expect(within(alt1).queryByRole("button", { name: "Remove Japanese" })).toBeNull();
    fireEvent.keyDown(input, { key: "Backspace" });
    expect(within(alt1).queryByRole("button", { name: "Remove German" })).toBeNull();
    expect(within(alt1).getByText("Pick at least one audio language.")).toBeTruthy();
  });

  it("previews the definition, debounced, and shows server validation inline", async () => {
    let fail = false;
    const api = routes({
      "POST /targets/preview": () =>
        fail
          ? {
              status: 400,
              body: apiError("invalid", "A language list must hold 1–16 languages.", "r-9"),
            }
          : { status: 200, body: PREVIEW },
    });
    renderNew();
    expect(await screen.findByText("items evaluated", { exact: false })).toBeTruthy();
    expect(screen.getByText("Heat")).toBeTruthy();
    const first = api.find("POST", "/targets/preview")[0];
    expect(first?.body).toEqual({ definition: GERMAN_HOUSEHOLD, instance_id: null });

    fail = true;
    fireEvent.click(within(alternative(1)).getByLabelText("All of"));
    expect(
      await screen.findByText("A language list must hold 1–16 languages.", {}, { timeout: 2000 }),
    ).toBeTruthy();
    expect(screen.getByText(/r-9/)).toBeTruthy();
  });

  it("shows the first ten sample items until asked for all", async () => {
    const samples = Array.from({ length: 14 }, (_, i) => ({
      ...PREVIEW.samples[0],
      item_id: i + 1,
      title: `Film ${i + 1}`,
    }));
    routes({ "POST /targets/preview": () => ({ status: 200, body: { ...PREVIEW, samples } }) });
    renderNew();
    expect(await screen.findByText("Film 10")).toBeTruthy();
    expect(screen.queryByText("Film 11")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show all 14" }));
    expect(screen.getByText("Film 14")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show fewer" }));
    expect(screen.queryByText("Film 14")).toBeNull();
  });
});

describe("target usage", () => {
  const used = { id: 5, name: "German household", definition: GERMAN_HOUSEHOLD, updated_at: 1 };
  const server = () =>
    mockApi({
      "GET /languages": { status: 200, body: LANGUAGES },
      "GET /instances": {
        status: 200,
        body: [instance({ id: 1, name: "Movies" }), instance({ id: 2, name: "Shows" })],
      },
      "POST /targets/preview": { status: 200, body: PREVIEW },
      "GET /targets": { status: 200, body: [{ ...used, used_by: [1, 2] }] },
      "GET /targets/{id}": { status: 200, body: { ...used, used_by: [2] } },
    });

  it("names the instances that use a target, linked to their assignments", async () => {
    server();
    renderPage(<TargetsPage />, { path: "/targets" });
    const shows = await screen.findByRole("link", { name: "Shows" });
    expect(shows.getAttribute("href")).toBe("/instances/2?tab=assignments");
    expect(screen.getByRole("link", { name: "Movies" }).getAttribute("href")).toBe(
      "/instances/1?tab=assignments",
    );
  });

  it("says where a target in use is chosen instead of offering a Delete that fails", async () => {
    server();
    renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    const shows = await screen.findByRole("link", { name: "Shows" });
    expect(shows.getAttribute("href")).toBe("/instances/2?tab=assignments");
    expect(screen.getByRole("button", { name: "Delete" })).toHaveProperty("disabled", true);
  });
});
