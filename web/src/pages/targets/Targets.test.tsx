import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { Link, Route, Routes, useNavigate } from "react-router";
import { renderPage } from "../../test/render";
import { stubResizeObserver, watching } from "../../test/resizeObserver";
import { formatDateTime } from "../../lib/format";
import { fromDef, ENGLISH_HOUSEHOLD, MAX_LANGS, toDef, validate } from "./model";
import { instance } from "../../test/fixtures";
import { TargetEditorPage } from "./TargetEditorPage";
import { TargetsPage } from "./TargetsPage";

// The shipped example has one alternative; the editor's tests need two to fall back, reorder and
// remove, and a language that is not the one the form starts with.
vi.mock("./model", async (original) => ({
  ...(await original<typeof import("./model")>()),
  ENGLISH_HOUSEHOLD: {
    name: "English household",
    accept: [
      { audio: { any_of: ["deu"] } },
      {
        audio: { any_of: ["$original"] },
        subtitles: { any_of: ["deu"], source: "any", forced: "exclude", sdh: "include" },
      },
    ],
    quality: { use_arr_cutoff: true, min_resolution: null, reject_low_sources: true },
    undetermined_audio: "unknown",
    undetermined_subtitles: "fail",
  },
}));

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
  subs_unclear: 0,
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
      body: { id: 5, name: "x", definition: ENGLISH_HOUSEHOLD, updated_at: 1, used_by: [] },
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
    expect(toDef(fromDef(ENGLISH_HOUSEHOLD))).toEqual(ENGLISH_HOUSEHOLD);
  });

  it("keeps accepting every source on a target saved before the setting, and checks the score", () => {
    const { reject_low_sources: _, ...quality } = ENGLISH_HOUSEHOLD.quality ?? {};
    const old = fromDef({ ...ENGLISH_HOUSEHOLD, quality });
    expect(old.rejectLowSources).toBe(false);
    expect(fromDef(ENGLISH_HOUSEHOLD).rejectLowSources).toBe(true);
    const m = fromDef(ENGLISH_HOUSEHOLD);
    m.minCfScore = "12x";
    expect(validate(m).cfScore).toBeTruthy();
    m.minCfScore = "2000000";
    expect(validate(m).cfScore).toBeTruthy();
    m.minCfScore = " -15 ";
    expect(validate(m).cfScore).toBeUndefined();
    expect(toDef(m).quality?.min_cf_score).toBe(-15);
    m.minCfScore = "";
    expect(toDef(m).quality).not.toHaveProperty("min_cf_score");
  });

  it("counts the name in characters and refuses control characters, as the server does", () => {
    const m = fromDef(ENGLISH_HOUSEHOLD);
    // 40 emoji are 80 UTF-16 units but 40 characters: the server takes them.
    m.name = "🎬".repeat(40);
    expect(validate(m).name).toBeUndefined();
    m.name = "a".repeat(65);
    expect(validate(m).name).toBe("At most 64 characters.");
    m.name = "a\tb";
    expect(validate(m).name).toBe("Use no tabs or line breaks.");
  });

  it("keeps the hunt policy of a target as set, and stores nothing when none is", () => {
    const m = fromDef(ENGLISH_HOUSEHOLD);
    expect([m.huntMissing, m.huntQuality, m.huntAudio, m.subtitleFix]).toEqual(["", "", "", ""]);
    expect(toDef(m)).not.toHaveProperty("hunt");
    m.huntQuality = "off";
    m.subtitleFix = "bazarr";
    expect(toDef(m).hunt).toEqual({ hunt_quality: false, subtitle_fix: "bazarr" });
    const back = fromDef(toDef(m));
    expect([back.huntQuality, back.huntMissing, back.subtitleFix]).toEqual(["off", "", "bazarr"]);
  });

  it("keeps unclear subtitles unknown on a target saved before the setting", () => {
    const { undetermined_subtitles: _, ...old } = ENGLISH_HOUSEHOLD;
    expect(fromDef(old).undeterminedSubtitles).toBe("unknown");
    expect(toDef(fromDef(old)).undetermined_subtitles).toBe("unknown");
    expect(fromDef(ENGLISH_HOUSEHOLD).undeterminedSubtitles).toBe("fail");
  });

  it("keeps upgrade_until only while a later alternative is left to fall back on", () => {
    const def = { ...ENGLISH_HOUSEHOLD, upgrade_until: 1 };
    const m = fromDef(def);
    expect(toDef(m)).toEqual(def);
    m.alternatives.pop();
    expect(toDef(m)).toEqual({
      ...ENGLISH_HOUSEHOLD,
      accept: ENGLISH_HOUSEHOLD.accept.slice(0, 1),
    });
  });

  it("reports the server's schema limits", () => {
    const m = fromDef(ENGLISH_HOUSEHOLD);
    const [a, b] = m.alternatives;
    if (!a || !b) throw new Error("two alternatives expected");
    m.name = " ";
    a.audio.langs = [];
    b.audio.enabled = false;
    b.subtitles.enabled = false;
    const p = validate(m);
    expect(p.name).toBe("Enter a name.");
    expect(p.alts).toEqual([
      { text: "Pick at least one audio language.", side: "audio" },
      { text: "Require audio, subtitles, or both in this alternative.", side: "both" },
    ]);
  });

  it("names both rules in one problem about both when both are wrong", () => {
    const m = fromDef(ENGLISH_HOUSEHOLD);
    const alt = m.alternatives[1];
    if (!alt) throw new Error("two alternatives expected");
    const problem = () => validate(m).alts[1];
    alt.audio.langs = [];
    alt.subtitles.langs = [];
    expect(problem()).toEqual({
      text: "Pick at least one audio and one subtitles language.",
      side: "both",
    });
    const many = Array.from({ length: MAX_LANGS + 1 }, (_, i) => `l${i}`);
    alt.audio.langs = many;
    alt.subtitles.langs = many;
    expect(problem()).toEqual({
      text: `At most ${MAX_LANGS} audio and ${MAX_LANGS} subtitles languages.`,
      side: "both",
    });
    alt.audio.langs = [];
    expect(problem()).toEqual({
      text: `Pick at least one audio language. At most ${MAX_LANGS} subtitles languages.`,
      side: "both",
    });
    // One rule wrong: the problem is about that rule alone.
    alt.subtitles.langs = ["deu"];
    expect(problem()).toEqual({ text: "Pick at least one audio language.", side: "audio" });
  });
});

describe("target builder", () => {
  it("says when edits are unsaved, and discards them back to what is saved", async () => {
    mockApi({
      "GET /targets": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
    });
    renderPage(<TargetEditorPage />, { path: "/targets/new", route: "/targets/new" });
    const name = await screen.findByDisplayValue("English household");
    // A new target can be created as offered: its bar stays in reach on a phone too.
    expect(screen.getByText("No changes").parentElement?.hasAttribute("data-idle")).toBe(false);
    const discard = screen.getByRole("button", { name: "Discard" });
    expect(discard.getAttribute("aria-disabled")).toBe("true");
    fireEvent.change(name, { target: { value: "Mine" } });
    expect(screen.getByText("Unsaved changes")).toBeTruthy();
    fireEvent.click(discard);
    expect(await screen.findByDisplayValue("English household")).toBeTruthy();
    expect(screen.getByText("No changes")).toBeTruthy();
  });

  it("ships an example that asks for English audio only", async () => {
    const real = await vi.importActual<typeof import("./model")>("./model");
    expect(real.ENGLISH_HOUSEHOLD.name).toBe("English household");
    expect(real.ENGLISH_HOUSEHOLD.accept).toEqual([{ audio: { any_of: ["eng"] } }]);
    expect(real.ENGLISH_HOUSEHOLD.undetermined_subtitles).toBe("fail");
  });

  it("seeds a new target with the English household example", async () => {
    const api = routes();
    renderNew();
    expect(await screen.findByDisplayValue("English household")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(api.find("POST", "/targets")).toHaveLength(1));
    expect(api.find("POST", "/targets")[0]?.body).toEqual(ENGLISH_HOUSEHOLD);
  });

  it("shows a failed save in the save bar and clears it on the next edit", async () => {
    routes({
      "POST /targets": () => ({
        status: 409,
        body: apiError("conflict", "The definition changed meanwhile."),
      }),
    });
    renderNew();
    await screen.findByDisplayValue("English household");
    const create = screen.getByRole("button", { name: "Create target" });
    fireEvent.click(create);
    const bar = create.parentElement?.parentElement as HTMLElement;
    expect((await within(bar).findByRole("alert")).textContent).toContain(
      "The definition changed meanwhile.",
    );
    fireEvent.click(screen.getByLabelText("Use the *arr's cutoff"));
    expect(within(bar).queryByRole("alert")).toBeNull();
  });

  it("keeps the save bar's height on the form, for its fields to keep clear of", async () => {
    const observed = stubResizeObserver();
    routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    const create = screen.getByRole("button", { name: "Create target" });
    const bar = create.parentElement?.parentElement as HTMLElement;
    const form = bar.parentElement as HTMLElement;
    expect(form.tagName).toBe("FORM");
    expect(watching(observed, bar)).toHaveLength(1);
    // Grown with a failed save's message on a phone.
    watching(observed, bar)[0]?.report(164);
    expect(form.style.getPropertyValue("--save-bar-h")).toBe("164px");
  });

  it("shows a taken name on the Name field", async () => {
    routes({
      "POST /targets": () => ({
        status: 409,
        body: apiError("name_taken", "A target with this name exists."),
      }),
    });
    renderNew();
    const name = await screen.findByDisplayValue("English household");
    const create = screen.getByRole("button", { name: "Create target" });
    fireEvent.click(create);
    await waitFor(() => expect(name.getAttribute("aria-invalid")).toBe("true"));
    expect(document.activeElement).toBe(name);
    const said = (name.getAttribute("aria-describedby") ?? "")
      .split(" ")
      .map((id) => document.getElementById(id)?.textContent)
      .join(" ");
    expect(said).toContain("A target with this name exists.");
    expect(
      within(create.parentElement?.parentElement as HTMLElement).queryByRole("alert"),
    ).toBeNull();
    fireEvent.change(name, { target: { value: "English household 2" } });
    expect(name.getAttribute("aria-invalid")).toBeNull();
  });

  it("keeps the saved confirmation after creating moves to /targets/:id", async () => {
    routes();
    renderNew();
    expect(await screen.findByDisplayValue("English household")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    expect(await screen.findByText("Saved “x”.")).toBeTruthy();
    // The editor at /targets/5 may render a moment later on a busy machine, and says it a moment
    // after that, to be read out; the note must then stay.
    expect(await screen.findByRole("button", { name: "Save target" })).toBeTruthy();
    expect(await screen.findByText("Saved “x”.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 100));
    expect(screen.getByText("Saved “x”.")).toBeTruthy();
  });

  it("says it created the target once the new editor is in place, with focus on Save", async () => {
    routes();
    renderNew();
    expect(await screen.findByDisplayValue("English household")).toBeTruthy();
    // A browser focuses the button it clicks.
    const create = screen.getByRole("button", { name: "Create target" });
    create.focus();
    fireEvent.click(create);
    const save = await screen.findByRole("button", { name: "Save target" });
    // The status mounted with the new editor, empty; the text comes after, to be read out.
    const status = within(save.parentElement?.parentElement as HTMLElement).getByRole("status");
    expect(status.textContent).toBe("");
    // The form that had focus went; focus goes on to Save instead of dropping to <body>.
    await waitFor(() => expect(document.activeElement).toBe(save));
    await waitFor(() => expect(status.textContent).toBe("Saved “x”."));
    // An edit answers it.
    fireEvent.click(screen.getByLabelText("Use the *arr's cutoff"));
    expect(status.textContent).toBe("Unsaved changes");
    expect(status.parentElement?.hasAttribute("data-idle")).toBe(false);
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
    expect(await screen.findByDisplayValue("English household")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    expect(await screen.findByText("Saved “x”.")).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    // Back goes with the page it was on, and focus with it, to <body>.
    const back = await screen.findByRole("button", { name: "Back" });
    back.focus();
    fireEvent.click(back);
    // The entry the create left still carries its "Saved" state; a POP is no create.
    const save = await screen.findByRole("button", { name: "Save target" });
    const status = within(save.parentElement?.parentElement as HTMLElement).getByRole("status");
    await new Promise((r) => setTimeout(r, 200));
    expect(status.textContent).toBe("No changes");
    // A phone lets the bar of an unchanged stored target rest at the form's end.
    expect(status.parentElement?.hasAttribute("data-idle")).toBe(true);
    expect(document.activeElement).toBe(document.body);
  });

  it("builds the definition from alternatives, modes, $original and subtitle options", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    await waitFor(() => expect(within(alternative(1)).getByText("German")).toBeTruthy());

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Custom" } });
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 2" }));

    const alt1 = alternative(1);
    fireEvent.click(within(alt1).getByLabelText("All of"));
    pickLanguage(alt1, "Audio languages", "eng", "English");

    fireEvent.click(screen.getByRole("button", { name: "Add alternative" }));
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
    fireEvent.change(screen.getByLabelText("Minimum custom-format score"), {
      target: { value: "-20" },
    });
    fireEvent.click(screen.getByLabelText("Meet the profile's cutoff score"));
    fireEvent.click(screen.getByLabelText("Reject CAM, telesync and screener releases"));
    fireEvent.change(screen.getByLabelText("Undetermined audio"), {
      target: { value: "assume_original" },
    });
    expect((screen.getByLabelText("Unclear subtitles") as HTMLSelectElement).value).toBe("fail");
    fireEvent.change(screen.getByLabelText("Unclear subtitles"), { target: { value: "unknown" } });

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
      quality: {
        use_arr_cutoff: false,
        min_resolution: 1080,
        min_cf_score: -20,
        meets_cutoff_score: true,
        reject_low_sources: false,
      },
      undetermined_audio: "assume_original",
      undetermined_subtitles: "unknown",
    });
  });

  it("sets which alternatives the hunt keeps searching for", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    const until = screen.getByLabelText("Keep hunting until");
    expect((until as HTMLSelectElement).value).toBe("");
    fireEvent.change(until, { target: { value: "1" } });
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(api.find("POST", "/targets")).toHaveLength(1));
    expect(api.find("POST", "/targets")[0]?.body).toEqual({
      ...ENGLISH_HOUSEHOLD,
      upgrade_until: 1,
    });

    // With a single alternative there is nothing to fall back on.
    expect(await screen.findByRole("button", { name: "Save target" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 2" }));
    expect(screen.queryByLabelText("Keep hunting until")).toBeNull();
  });

  it("marks which alternatives end the hunt and which are only fallbacks", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    expect(within(alternative(1)).queryByText("Goal")).toBeNull();
    fireEvent.change(screen.getByLabelText("Keep hunting until"), { target: { value: "1" } });
    expect(within(alternative(1)).getByText("Goal")).toBeTruthy();
    expect(within(alternative(2)).getByText("Fallback")).toBeTruthy();
  });

  it("reorders alternatives and keeps focus on the moved one's arrow", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    await waitFor(() => expect(within(alternative(1)).getByText("German")).toBeTruthy());
    expect(
      within(alternative(1)).getByRole("button", { name: "Move alternative 1 up" }),
    ).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("button", { name: "Move alternative 1 down" }));
    // Now last, its Down arrow is disabled: focus goes to its Up arrow.
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("button", { name: "Move alternative 2 up" }),
      ),
    );
    expect(within(alternative(2)).getByText("German")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create target" }));
    await waitFor(() => expect(api.find("POST", "/targets")).toHaveLength(1));
    expect(
      (api.find("POST", "/targets")[0]?.body as typeof ENGLISH_HOUSEHOLD | undefined)?.accept,
    ).toEqual([ENGLISH_HOUSEHOLD.accept[1], ENGLISH_HOUSEHOLD.accept[0]]);
  });

  it("moves focus on to what followed a removed alternative", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    fireEvent.click(screen.getByRole("button", { name: "Add alternative" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 1" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(alternative(1)).getByRole("heading", { name: "Alternative 1" }),
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Remove alternative 2" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add alternative" })),
    );
  });

  it("takes focus to the first problem when a save is blocked", async () => {
    const api = routes();
    renderNew();
    await screen.findByDisplayValue("English household");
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
    await screen.findByDisplayValue("English household");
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
    await screen.findByDisplayValue("English household");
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

  it("describes by an alternative's error only the rule it is about", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    const alt2 = alternative(2);
    await waitFor(() => expect(within(alt2).getByText("German")).toBeTruthy());
    const said = (el: HTMLElement) =>
      (el.getAttribute("aria-describedby") ?? "")
        .split(" ")
        .filter(Boolean)
        .map((id) => document.getElementById(id)?.textContent);
    const control = (role: string, name: string) => within(alt2).getByRole(role, { name });
    // Audio's error: the audio rule's box and picker hear it, the subtitles rule's do not.
    fireEvent.keyDown(control("combobox", "Audio languages"), { key: "Backspace" });
    const audioError = "Pick at least one audio language.";
    expect(within(alt2).getByText(audioError)).toBeTruthy();
    expect(said(control("checkbox", "Require audio"))).toEqual([audioError]);
    expect(said(control("combobox", "Audio languages"))).toContain(audioError);
    expect(said(control("checkbox", "Require subtitles"))).toEqual([]);
    expect(said(control("combobox", "Subtitles languages"))).not.toContain(audioError);
    // And the other way round.
    pickLanguage(alt2, "Audio languages", "eng", "English");
    fireEvent.keyDown(control("combobox", "Subtitles languages"), { key: "Backspace" });
    const subsError = "Pick at least one subtitles language.";
    expect(within(alt2).getByText(subsError)).toBeTruthy();
    expect(said(control("checkbox", "Require subtitles"))).toEqual([subsError]);
    expect(said(control("combobox", "Subtitles languages"))).toContain(subsError);
    expect(said(control("checkbox", "Require audio"))).toEqual([]);
    expect(said(control("combobox", "Audio languages"))).not.toContain(subsError);
  });

  it("marks a stored rule with more languages than allowed as invalid", async () => {
    // Only a stored definition can hold more: the picker stops adding at the limit.
    const many = Array.from({ length: MAX_LANGS + 1 }, (_, i) => `l${i}`);
    routes({
      "GET /targets/{id}": () => ({
        status: 200,
        body: {
          id: 5,
          name: "x",
          definition: { ...ENGLISH_HOUSEHOLD, accept: [{ audio: { any_of: many } }] },
          updated_at: 1,
          used_by: [],
        },
      }),
    });
    renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    const alt1 = await screen.findByRole("region", { name: "Alternative 1" });
    expect(within(alt1).getByText(`At most ${MAX_LANGS} audio languages.`)).toBeTruthy();
    const audio = within(alt1).getByRole("combobox", { name: "Audio languages" });
    expect(audio.getAttribute("aria-invalid")).toBe("true");
  });

  it("describes both language pickers by one error when neither has a language", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("English household");
    const alt2 = alternative(2);
    await waitFor(() => expect(within(alt2).getByText("German")).toBeTruthy());
    const said = (el: HTMLElement) =>
      (el.getAttribute("aria-describedby") ?? "")
        .split(" ")
        .filter(Boolean)
        .map((id) => document.getElementById(id)?.textContent);
    const audio = within(alt2).getByRole("combobox", { name: "Audio languages" });
    const subs = within(alt2).getByRole("combobox", { name: "Subtitles languages" });
    fireEvent.keyDown(audio, { key: "Backspace" });
    fireEvent.keyDown(subs, { key: "Backspace" });
    const error = "Pick at least one audio and one subtitles language.";
    expect(within(alt2).getByText(error)).toBeTruthy();
    // Each picker marked invalid hears why.
    for (const picker of [audio, subs]) {
      expect(picker.getAttribute("aria-invalid")).toBe("true");
      expect(said(picker)).toContain(error);
    }
  });

  it("operates the language picker from the keyboard", async () => {
    routes();
    renderNew();
    await screen.findByDisplayValue("English household");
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
      definition: { ...ENGLISH_HOUSEHOLD, name: "Preview" },
      instance_id: null,
    });

    fail = true;
    fireEvent.click(within(alternative(1)).getByLabelText("All of"));
    expect(await screen.findByText("A language list must hold 1–16 languages.")).toBeTruthy();
    expect(screen.getByText(/r-9/)).toBeTruthy();
  });

  it("says what saving a stored target changes", async () => {
    const stored = { id: 5 };
    const api = routes({
      "GET /targets/{id}": () => ({
        status: 200,
        body: { id: 5, name: "German", definition: ENGLISH_HOUSEHOLD, updated_at: 1, used_by: [] },
      }),
      "POST /targets/preview": () => ({
        status: 200,
        body: {
          ...PREVIEW,
          change: {
            items: 40,
            new_findings: 12,
            cleared: 2,
            changed: 0,
            searches_added: 5,
            searches_saved: 2,
            samples: [
              {
                item_id: 9,
                title: "Alien",
                before: "ok",
                after: "violation",
                kinds: ["audio"],
                audio: ["eng"],
              },
            ],
          },
        },
      }),
    });
    renderPage(<TargetEditorPage />, { path: `/targets/${stored.id}`, route: "/targets/:id" });
    const change = await screen.findByRole("region", { name: "What saving changes" });
    expect(within(change).getByText("12")).toBeTruthy();
    expect(within(change).getByText(/up to 5 more, up to 2 fewer/)).toBeTruthy();
    expect(within(change).getByRole("link", { name: "Alien", hidden: true })).toBeTruthy();
    const body = api.find("POST", "/targets/preview")[0]?.body as { target_id?: number };
    expect(body.target_id).toBe(stored.id);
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
      expect(live().map((e) => e.textContent)).toEqual(["12 items evaluated, 3 below target."]),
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
    await waitFor(() => expect(held).toHaveLength(2));
    expect(held[0]?.signal.aborted).toBe(true);
    expect(held[1]?.signal.aborted).toBe(false);
  });

  it("keeps the editor when the refresh after a save fails", async () => {
    let loads = 0;
    const stored = { id: 5, name: "x", definition: ENGLISH_HOUSEHOLD, updated_at: 1, used_by: [] };
    routes({
      "GET /targets/{id}": () =>
        ++loads === 1 ? { status: 200, body: stored } : { status: 502, body: apiError("internal") },
      "PUT /targets/{id}": () => ({ status: 200, body: stored }),
    });
    renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    // An edit first: a target as it is stored has nothing to save.
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "y" } });
    fireEvent.click(screen.getByRole("button", { name: "Save target" }));
    await waitFor(() => expect(loads).toBe(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByText("Saved “x”.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save target" })).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("offers nothing to save on a stored target until it is edited", async () => {
    const stored = { id: 5, name: "x", definition: ENGLISH_HOUSEHOLD, updated_at: 1, used_by: [] };
    routes({ "GET /targets/{id}": () => ({ status: 200, body: stored }) });
    renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    const save = await screen.findByRole("button", { name: "Save target" });
    expect(save.getAttribute("aria-disabled")).toBe("true");
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "y" } });
    await waitFor(() => expect(save.getAttribute("aria-disabled")).toBeNull());
  });

  it("cancels loading a target when the page goes", async () => {
    const held = hold(routes(), /\/targets\/5$/);
    const view = renderPage(<TargetEditorPage />, { path: "/targets/5", route: "/targets/:id" });
    await waitFor(() => expect(held).toHaveLength(1));
    view.unmount();
    expect(held[0]?.signal.aborted).toBe(true);
  });

  it("counts the items only unclear subtitle data decides", async () => {
    routes({
      "POST /targets/preview": () => ({ status: 200, body: { ...PREVIEW, subs_unclear: 3 } }),
    });
    renderNew();
    const card = await screen.findByRole("region", { name: "Live preview" });
    expect(
      await within(card).findByText("3 items decided only by unclear subtitle data."),
    ).toBeTruthy();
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
  const used = { id: 5, name: "English household", definition: ENGLISH_HOUSEHOLD, updated_at: 1 };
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

  it("links a used target to its findings", async () => {
    server();
    renderPage(<TargetsPage />, { path: "/targets" });
    const link = await screen.findByRole("link", { name: "Show its findings" });
    expect(link.getAttribute("href")).toBe("/findings?target=5");
  });

  it("gives the exact time behind a target's last update", async () => {
    server();
    const { container } = renderPage(<TargetsPage />, { path: "/targets" });
    await screen.findByRole("link", { name: "English household" });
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
    expect(await screen.findByRole("link", { name: "English household" })).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    fireEvent.click(await screen.findByRole("link", { name: "Targets" }));
    await waitFor(() => expect(lists).toBe(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByRole("link", { name: "English household" })).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("spells out each alternative by language name, with the quality settings", async () => {
    mockApi({
      "GET /languages": { status: 200, body: LANGUAGES },
      "GET /instances": { status: 200, body: [] },
      "GET /targets": {
        status: 200,
        body: [
          {
            ...used,
            definition: {
              ...ENGLISH_HOUSEHOLD,
              quality: { use_arr_cutoff: true, min_resolution: 1080 },
            },
            used_by: [],
          },
        ],
      },
    });
    renderPage(<TargetsPage />, { path: "/targets" });
    const accepts = await screen.findByRole("list", { name: "Accepts" });
    await waitFor(() =>
      expect(accepts.textContent).toBe("Audio Germanor Audio Original language Subtitles German"),
    );
    expect(screen.getByText("≥ 1080p · *arr cutoff")).toBeTruthy();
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
