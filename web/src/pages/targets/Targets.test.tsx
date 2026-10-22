import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { Link, Route, Routes, useNavigate } from "react-router";
import { renderPage } from "../../test/render";
import { formatDateTime } from "../../lib/format";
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

/** Leaves the requests to matching paths unanswered, to see whether they get cancelled. */
function hold(api: ReturnType<typeof mockApi>, path: RegExp) {
  const answer = api.fetch.getMockImplementation();
  if (!answer) throw new Error("mockApi answers through its implementation");
  const held: Request[] = [];
  api.fetch.mockImplementation((input, init) => {
    const req = input instanceof Request ? input : new Request(input, init);
    if (!path.test(new URL(req.url).pathname)) return answer(input, init);
    held.push(req);
    return new Promise<Response>(() => {});
  });
  return held;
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

  it("shows a failed save in the save bar and clears it on the next edit", async () => {
    routes({
      "POST /targets": () => ({
        status: 409,
        body: apiError("conflict", "The definition changed meanwhile."),
      }),
    });
    renderNew();
    await screen.findByDisplayValue("German household");
    const create = screen.getByRole("button", { name: "Create target" });
    fireEvent.click(create);
    const bar = create.parentElement as HTMLElement;
    expect((await within(bar).findByRole("alert")).textContent).toContain(
      "The definition changed meanwhile.",
    );
    fireEvent.click(screen.getByLabelText("Use the *arr's cutoff"));
    expect(within(bar).queryByRole("alert")).toBeNull();
  });

  it("shows a taken name on the Name field", async () => {
    routes({
      "POST /targets": () => ({
        status: 409,
        body: apiError("name_taken", "A target with this name exists."),
      }),
    });
    renderNew();
    const name = await screen.findByDisplayValue("German household");
    const create = screen.getByRole("button", { name: "Create target" });
    fireEvent.click(create);
    await waitFor(() => expect(name.getAttribute("aria-invalid")).toBe("true"));
    expect(document.activeElement).toBe(name);
    const said = (name.getAttribute("aria-describedby") ?? "")
      .split(" ")
      .map((id) => document.getElementById(id)?.textContent)
      .join(" ");
    expect(said).toContain("A target with this name exists.");
    expect(within(create.parentElement as HTMLElement).queryByRole("alert")).toBeNull();
    fireEvent.change(name, { target: { value: "German household 2" } });
    expect(name.getAttribute("aria-invalid")).toBeNull();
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

  it("says it created the target once the new editor is in place, with focus on Save", async () => {
    routes();
    renderNew();
    expect(await screen.findByDisplayValue("German household")).toBeTruthy();
    // A browser focuses the button it clicks.
    const create = screen.getByRole("button", { name: "Create target" });
    create.focus();
    fireEvent.click(create);
    const save = await screen.findByRole("button", { name: "Save target" });
    // The status mounted with the new editor, empty; the text comes after, to be read out.
    const status = within(save.parentElement as HTMLElement).getByRole("status");
    expect(status.textContent).toBe("");
    // The form that had focus went; focus goes on to Save instead of dropping to <body>.
    await waitFor(() => expect(document.activeElement).toBe(save));
    await waitFor(() => expect(status.textContent).toBe('Saved "x".'));
    // An edit answers it.
    fireEvent.click(screen.getByLabelText("Use the *arr's cutoff"));
    expect(status.textContent).toBe("");
  });

  it("says nothing and leaves focus alone on coming back to a created target", async () => {
    routes();
    function Away() {
      const navigate = useNavigate();
      return (
        <button type="button" onClick={() => void navigate(-1)}>
          Back
        </button>
      );
    }
    renderPage(
      <>
        <Link to="/elsewhere">Elsewhere</Link>
        <Routes>
          <Route path="/targets/:id" element={<TargetEditorPage />} />
          <Route path="/elsewhere" element={<Away />} />
        </Routes>
      </>,
      { path: "/targets/new" },
    );
    expect(await screen.findByDisplayValue("German household")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    expect(await screen.findByText('Saved "x".')).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    // Back goes with the page it was on, and focus with it, to <body>.
    const back = await screen.findByRole("button", { name: "Back" });
    back.focus();
    fireEvent.click(back);
    // The entry the create left still carries its "Saved" state; a POP is no create.
    const save = await screen.findByRole("button", { name: "Save target" });
    const status = within(save.parentElement as HTMLElement).getByRole("status");
    await new Promise((r) => setTimeout(r, 200));
    expect(status.textContent).toBe("");
    expect(document.activeElement).toBe(document.body);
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

  it("moves focus on to what followed a removed alternative", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    fireEvent.click(screen.getByRole("button", { name: "+ Add alternative" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 1" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(alternative(1)).getByRole("heading", { name: "Alternative 1" }),
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 2" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("button", { name: "+ Add alternative" }),
      ),
    );
  });

  it("takes focus to the first problem when a save is blocked", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    const alt1 = alternative(1);
    await waitFor(() => expect(within(alt1).getByText("German")).toBeTruthy());
    const audio = within(alt1).getByRole("combobox", { name: "Audio languages" });
    fireEvent.keyDown(audio, { key: "Backspace" });
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(document.activeElement).toBe(audio));

    // An error without a field of its own: focus goes to the message.
    pickLanguage(alt1, "Audio languages", "eng", "English");
    const alt2 = alternative(2);
    fireEvent.click(within(alt2).getByLabelText("Require audio"));
    fireEvent.click(within(alt2).getByLabelText("Require subtitles"));
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() =>
      expect(document.activeElement?.textContent).toBe(
        "Require audio, subtitles, or both in this alternative.",
      ),
    );
    expect(api.find("POST", "/targets")).toHaveLength(0);
  });

  it("describes an alternative's Require boxes by its error while it shows", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    const alt2 = alternative(2);
    const audio = within(alt2).getByRole("checkbox", { name: "Require audio" });
    expect(audio.getAttribute("aria-describedby")).toBeNull();
    fireEvent.click(audio);
    fireEvent.click(within(alt2).getByRole("checkbox", { name: "Require subtitles" }));
    const error = "Require audio, subtitles, or both in this alternative.";
    for (const name of ["Require audio", "Require subtitles"]) {
      expect(within(alt2).getByRole("checkbox", { name, description: error })).toBeTruthy();
    }
    fireEvent.click(audio);
    expect(within(alt2).queryByText(error)).toBeNull();
    expect(audio.getAttribute("aria-describedby")).toBeNull();
  });

  it("describes a language picker by its alternative's error while it shows", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("German household");
    const alt1 = alternative(1);
    await waitFor(() => expect(within(alt1).getByText("German")).toBeTruthy());
    const audio = within(alt1).getByRole("combobox", { name: "Audio languages" });
    const ids = () => (audio.getAttribute("aria-describedby") ?? "").split(" ").filter(Boolean);
    const said = () => ids().map((id) => document.getElementById(id)?.textContent);
    expect(said()).not.toContain("Pick at least one audio language.");
    fireEvent.keyDown(audio, { key: "Backspace" });
    // The error, after the picker's own hint.
    expect(said()).toEqual([
      "Passes if the file has at least one of these.",
      "Pick at least one audio language.",
    ]);
    pickLanguage(alt1, "Audio languages", "eng", "English");
    expect(ids()).toHaveLength(1);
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
    expect(await screen.findByText("Heat")).toBeTruthy();
    expect(screen.getByText("Heat")).toBeTruthy();
    const first = api.find("POST", "/targets/preview")[0];
    expect(first?.body).toEqual({
      definition: { ...GERMAN_HOUSEHOLD, name: "Preview" },
      instance_id: null,
    });

    fail = true;
    fireEvent.click(within(alternative(1)).getByLabelText("All of"));
    expect(
      await screen.findByText("A language list must hold 1–16 languages.", {}, { timeout: 2000 }),
    ).toBeTruthy();
    expect(screen.getByText(/r-9/)).toBeTruthy();
  });

  it("does not re-run the preview when only the name changes", async () => {
    const api = routes();
    renderNew();
    expect(await screen.findByText("Heat")).toBeTruthy();
    expect(api.find("POST", "/targets/preview")).toHaveLength(1);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Custom" } });
    await new Promise((r) => setTimeout(r, 500));
    expect(api.find("POST", "/targets/preview")).toHaveLength(1);
  });

  it("never previews a definition that was invalid when it was debounced", async () => {
    const audio = (c: Call) =>
      (c.body as { definition: { accept: { audio?: { any_of?: string[] } }[] } }).definition
        .accept[0]?.audio?.any_of ?? [];
    const api = routes({
      "POST /targets/preview": (c) =>
        audio(c).length === 0
          ? { status: 400, body: apiError("invalid", "A language list must hold 1–16 languages.") }
          : { status: 200, body: PREVIEW },
    });
    renderNew();
    expect(await screen.findByText("Heat")).toBeTruthy();
    const alt1 = alternative(1);
    await waitFor(() => expect(within(alt1).getByText("German")).toBeTruthy());
    fireEvent.keyDown(within(alt1).getByRole("combobox", { name: "Audio languages" }), {
      key: "Backspace",
    });
    expect(within(alt1).getByText("Pick at least one audio language.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 500));
    pickLanguage(alt1, "Audio languages", "eng", "English");
    await waitFor(() => expect(api.find("POST", "/targets/preview")).toHaveLength(2));
    expect(audio(api.find("POST", "/targets/preview")[1] as Call)).toEqual(["eng"]);
    expect(api.find("POST", "/targets/preview").map(audio)).not.toContainEqual([]);
    expect(screen.queryByText(/A language list must hold/)).toBeNull();
  });

  it("announces only a summary of the preview", async () => {
    routes();
    renderNew();
    const card = await screen.findByRole("region", { name: "Live preview" });
    expect(await within(card).findByText("Heat")).toBeTruthy();
    const live = () => [...card.querySelectorAll("[role=status], [aria-live]")];
    await waitFor(() =>
      expect(live().map((e) => e.textContent)).toEqual(["12 items evaluated, 3 violations."]),
    );
    fireEvent.click(within(alternative(1)).getByRole("button", { name: "Remove German" }));
    await waitFor(() =>
      expect(live().map((e) => e.textContent)).toEqual([
        "Fix the highlighted problems to see the preview.",
      ]),
    );
  });

  it("cancels a preview the next edit supersedes", async () => {
    const held = hold(routes(), /\/targets\/preview$/);
    renderNew();
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(within(alternative(1)).getByLabelText("All of"));
    await waitFor(() => expect(held).toHaveLength(2), { timeout: 2000 });
    expect(held[0]?.signal.aborted).toBe(true);
    expect(held[1]?.signal.aborted).toBe(false);
  });

  it("keeps the editor when the refresh after a save fails", async () => {
    let loads = 0;
    const stored = { id: 5, name: "x", definition: GERMAN_HOUSEHOLD, updated_at: 1, used_by: [] };
    routes({
      "GET /targets/{id}": () =>
        ++loads === 1 ? { status: 200, body: stored } : { status: 502, body: apiError("internal") },
      "PUT /targets/{id}": () => ({ status: 200, body: stored }),
    });
    renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    fireEvent.click(await screen.findByRole("button", { name: "Save target" }));
    await waitFor(() => expect(loads).toBe(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByText('Saved "x".')).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save target" })).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("cancels loading a target when the page goes", async () => {
    const held = hold(routes(), /\/targets\/5$/);
    const view = renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    await waitFor(() => expect(held).toHaveLength(1));
    view.unmount();
    expect(held[0]?.signal.aborted).toBe(true);
  });

  it("counts one evaluated item as an item", async () => {
    routes({ "POST /targets/preview": () => ({ status: 200, body: { ...PREVIEW, total: 1 } }) });
    renderNew();
    const card = await screen.findByRole("region", { name: "Live preview" });
    await within(card).findByText("Heat");
    expect(card.querySelector("p strong")?.parentElement?.textContent).toBe("1 item evaluated");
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

  it("says the list is loading while its placeholders show", async () => {
    hold(server(), /\/targets$/);
    renderPage(<TargetsPage />, { path: "/targets" });
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Loading…"));
  });

  it("gives the exact time behind a target's last update", async () => {
    server();
    const { container } = renderPage(<TargetsPage />, { path: "/targets" });
    await screen.findByRole("link", { name: "German household" });
    expect(container.querySelector("time")?.title).toBe(formatDateTime(1));
  });

  it("keeps the list when a refresh fails", async () => {
    let lists = 0;
    mockApi({
      "GET /instances": { status: 200, body: [] },
      "GET /targets": () =>
        ++lists === 1
          ? { status: 200, body: [{ ...used, used_by: [] }] }
          : { status: 502, body: apiError("internal") },
    });
    renderPage(
      <>
        <Link to="/elsewhere">Elsewhere</Link>
        <Link to="/targets">Targets</Link>
        <Routes>
          <Route path="/targets" element={<TargetsPage />} />
          <Route path="/elsewhere" element={<p>Elsewhere</p>} />
        </Routes>
      </>,
      { path: "/targets" },
    );
    expect(await screen.findByRole("link", { name: "German household" })).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    fireEvent.click(await screen.findByRole("link", { name: "Targets" }));
    await waitFor(() => expect(lists).toBe(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByRole("link", { name: "German household" })).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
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
