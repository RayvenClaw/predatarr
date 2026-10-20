import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { instance } from "../../test/fixtures";
import { Link, Route, Routes, useNavigate } from "react-router";
import { currentLocation, renderPage } from "../../test/render";
import { InstanceDetailPage } from "./InstanceDetailPage";
import { InstanceForm } from "./InstanceForm";
import { InstancesPage } from "./InstancesPage";
import {
  bestUnit,
  clockText,
  offsetText,
  parseClock,
  parseOffset,
  rangeError,
  SETTING_GROUPS,
} from "./settingsSpec";

const INST = instance({ id: 7, name: "Movies" });

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

describe("instance form", () => {
  it("never pre-fills the API key and tests with the stored key via instance_id", async () => {
    const api = mockApi({
      "POST /instances/test": { status: 200, body: { ok: true, version: "5.14.0" } },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);

    const key = screen.getByLabelText<HTMLInputElement>("API key");
    expect(key.value).toBe("");
    expect(key.type).toBe("password");
    expect(screen.getByText(/A key is stored\. Enter a new one to replace it\./)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    expect(await screen.findByText(/Connected · version 5\.14\.0/)).toBeTruthy();

    const [call] = api.find("POST", "/instances/test");
    expect(call?.body).toEqual({
      kind: "radarr",
      base_url: "https://radarr.example.com",
      allow_http: false,
      instance_id: 7,
    });
    expect(call?.body).not.toHaveProperty("api_key");
  });

  it("sends a newly typed key instead of instance_id", async () => {
    const api = mockApi({
      "POST /instances/test": { status: 200, body: { ok: false, message: "Rejected." } },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "new-key" } });
    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    expect(await screen.findByText("Rejected.")).toBeTruthy();
    expect(api.find("POST", "/instances/test")[0]?.body).toEqual({
      kind: "radarr",
      base_url: "https://radarr.example.com",
      allow_http: false,
      api_key: "new-key",
    });
  });

  it("asks for the key again when the URL changes", async () => {
    const api = mockApi({});
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://other.example.com" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Changing the URL needs the API key again.")).toBeTruthy();
    expect(api.calls).toHaveLength(0);
  });

  it("PATCHes only the changed fields and surfaces api_key_required", async () => {
    const api = mockApi({
      "PATCH /instances/{id}": {
        status: 400,
        body: apiError("api_key_required", "Changing the URL requires entering the API key again."),
      },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Films" } });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(
      await screen.findByText("Changing the URL requires entering the API key again."),
    ).toBeTruthy();
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({ name: "Films" });
  });

  it("warns about plain HTTP and requires the opt-in", async () => {
    mockApi({});
    renderPage(<InstanceForm open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "http://radarr:7878" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Add instance" }));
    expect(await screen.findByText(/Plain HTTP needs/)).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Allow plain HTTP"));
    expect(screen.getByText(/same host or the same Docker network/)).toBeTruthy();
  });

  it("creates an instance with every field", async () => {
    const api = mockApi({ "POST /instances": { status: 201, body: INST } });
    let closed = false;
    renderPage(<InstanceForm open onOpenChange={(o) => (closed = !o)} />);
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "sonarr" } });
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Series" } });
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://sonarr.example.com" },
    });
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Add instance" }));
    await waitFor(() => expect(closed).toBe(true));
    expect(api.find("POST", "/instances")[0]?.body).toEqual({
      kind: "sonarr",
      name: "Series",
      base_url: "https://sonarr.example.com",
      api_key: "abc",
      allow_http: false,
    });
  });
});

describe("instances pages", () => {
  it("opens the add dialog from ?add=1", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(<InstancesPage />, { path: "/instances?add=1" });
    expect(await screen.findByRole("dialog", { name: "Add an instance" })).toBeTruthy();
  });

  it("opens the add dialog when ?add=1 arrives on the open page, and clears it on close", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(
      <>
        <Link to="/instances?add=1">Add an instance (palette)</Link>
        <InstancesPage />
      </>,
      { path: "/instances" },
    );
    fireEvent.click(screen.getByRole("link", { name: "Add an instance (palette)" }));
    const dialog = await screen.findByRole("dialog", { name: "Add an instance" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens the connection dialog from an ?edit=1 link on the open page", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    renderPage(
      <>
        <Link to="/instances/7?edit=1">Update the API key</Link>
        <InstanceDetailPage />
      </>,
      { path: "/instances/7", route: "/instances/:id" },
    );
    await screen.findByRole("heading", { level: 1, name: "Movies" });
    fireEvent.click(screen.getByRole("link", { name: "Update the API key" }));
    expect(await screen.findByRole("dialog", { name: "Edit Movies" })).toBeTruthy();
  });

  it("keeps unsaved settings when switching tabs and back", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Searches per hour"), {
      target: { value: "33" },
    });
    fireEvent.mouseDown(screen.getByRole("tab", { name: "Overview" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/7"));
    fireEvent.mouseDown(screen.getByRole("tab", { name: "Settings" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/7?tab=settings"));
    expect((screen.getByLabelText("Searches per hour") as HTMLInputElement).value).toBe("33");
    expect(screen.getByText("1 unsaved change")).toBeTruthy();
  });

  it("does not carry one instance's unsaved settings over to another", async () => {
    const other = instance({ id: 8, name: "Shows" });
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST, other] },
      "PATCH /instances/{id}": { status: 200, body: other },
    });
    renderPage(
      <>
        <Link to="/instances/8?tab=settings">Shows</Link>
        <InstanceDetailPage />
      </>,
      { path: "/instances/7?tab=settings", route: "/instances/:id" },
    );
    const perHour = await screen.findByLabelText("Searches per hour");
    const original = (perHour as HTMLInputElement).value;
    fireEvent.change(perHour, { target: { value: "33" } });
    expect(screen.getByText("1 unsaved change")).toBeTruthy();
    // Leaving with an unsaved change asks first; here the user goes anyway.
    const leave = vi.spyOn(window, "confirm").mockReturnValue(true);
    fireEvent.click(screen.getByRole("link", { name: "Shows" }));
    expect(leave).toHaveBeenCalledOnce();
    leave.mockRestore();
    await screen.findByRole("heading", { level: 1, name: "Shows" });
    expect((screen.getByLabelText("Searches per hour") as HTMLInputElement).value).toBe(original);
    expect(screen.queryByText("1 unsaved change")).toBeNull();
    expect(api.find("PATCH", "/instances/8")).toHaveLength(0);
  });

  it("opens a new instance's page at once, without a 'not found' first", async () => {
    let lists = 0;
    mockApi({
      // The refetch after the save fails: only what the save put in the cache can show it.
      "GET /instances": () =>
        ++lists === 1 ? { status: 200, body: [] } : { status: 503, body: apiError("internal") },
      "POST /instances": { status: 201, body: INST },
    });
    renderPage(
      <Routes>
        <Route path="/instances" element={<InstancesPage />} />
        <Route path="/instances/:id" element={<InstanceDetailPage />} />
      </Routes>,
      { path: "/instances?add=1" },
    );
    const dialog = await screen.findByRole("dialog", { name: "Add an instance" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Movies" } });
    fireEvent.change(within(dialog).getByLabelText("Base URL"), {
      target: { value: "https://radarr.example.com" },
    });
    fireEvent.change(within(dialog).getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add instance" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/7"));
    expect(await screen.findByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
    await waitFor(() => expect(lists).toBeGreaterThan(1));
    // The failed refresh keeps the page instead of replacing it with an error.
    expect(screen.getByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
    expect(screen.queryByText("Instance not found")).toBeNull();
  });

  it("deletes an instance without leaving its address in the history", async () => {
    let deleted = false;
    mockApi({
      "GET /instances": () => ({ status: 200, body: deleted ? [] : [INST] }),
      "DELETE /instances/{id}": () => {
        deleted = true;
        return { status: 204 };
      },
    });
    renderPage(
      <>
        <BackButton />
        <Routes>
          <Route path="/instances" element={<InstancesPage />} />
          <Route path="/instances/:id" element={<InstanceDetailPage />} />
        </Routes>
      </>,
      { path: "/instances/7", before: ["/"] },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete instance" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/"));
  });

  it("links an instance to its findings", async () => {
    mockApi({ "GET /instances": { status: 200, body: [{ ...INST, items: 12 }] } });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const link = await screen.findByRole("link", { name: "Show its findings" });
    expect(link.getAttribute("href")).toBe("/findings?instance=7");
  });

  it("PATCHes only changed settings, in seconds", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": { status: 200, body: INST },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const field = await screen.findByLabelText("Full sync every");
    expect((field as HTMLInputElement).value).toBe("1");
    const group = field.parentElement as HTMLElement;
    fireEvent.change(within(group).getByLabelText("Unit"), { target: { value: "hours" } });
    fireEvent.change(field, { target: { value: "12" } });
    fireEvent.change(screen.getByLabelText("Attempts before giving up"), {
      target: { value: "50" },
    });
    expect(await screen.findByText("Use 1 – 20.")).toBeTruthy();
    const save = screen.getByRole("button", { name: "Save settings" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Attempts before giving up"), {
      target: { value: "5" },
    });
    fireEvent.click(save);
    await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({
      settings: { full_sync_interval: 43_200, max_attempts: 5 },
    });
  });

  it("keeps the saved confirmation although the save bumps updated_at", async () => {
    let current = INST;
    mockApi({
      "GET /instances": () => ({ status: 200, body: [current] }),
      "PATCH /instances/{id}": () => {
        current = {
          ...INST,
          updated_at: INST.updated_at + 1,
          settings: { ...INST.settings, max_attempts: 5 },
        };
        return { status: 200, body: current };
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const field = await screen.findByLabelText("Attempts before giving up");
    fireEvent.change(field, { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    expect(await screen.findByText("Settings saved.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 100));
    expect(screen.getByText("Settings saved.")).toBeTruthy();
    expect((screen.getByLabelText("Attempts before giving up") as HTMLInputElement).value).toBe(
      "5",
    );
  });
});

describe("settings spec", () => {
  it("matches the SPEC §5.5 ranges", () => {
    const all = SETTING_GROUPS.flatMap((g) => g.specs);
    const spec = (key: string) => {
      const found = all.find((s) => s.key === key);
      if (!found) throw new Error(key);
      return found;
    };
    expect(rangeError(spec("cycle_interval"), 299)).not.toBeNull();
    expect(rangeError(spec("cycle_interval"), 300)).toBeNull();
    expect(rangeError(spec("exhausted_retry_after"), 0)).toBeNull();
    expect(rangeError(spec("season_pack_threshold"), 0.05)).not.toBeNull();
    expect(rangeError(spec("daily_search_cap"), 10_000)).toBeNull();
    expect(rangeError(spec("daily_upgrade_cap"), 0)).not.toBeNull();
    expect(rangeError(spec("daily_upgrade_cap"), 50)).toBeNull();
    expect(rangeError(spec("queue_daily_actions"), 0)).not.toBeNull();
    expect(rangeError(spec("queue_daily_actions"), 1000)).toBeNull();
    expect(rangeError(spec("queue_stalled_after"), 3599)).not.toBeNull();
    expect(rangeError(spec("queue_blocked_after"), 30 * 86_400)).toBeNull();
    // The message states the range, not the hint's prose.
    expect(rangeError(spec("daily_upgrade_cap"), 0)).toBe("Use 1 – 10,000.");
    expect(rangeError(spec("bazarr_daily_cap"), 0)).toBe("Use 1 – 1,000.");
    expect(rangeError(spec("cycle_interval"), 299)).toBe("Use 5 min – 1 day.");
    expect(rangeError(spec("exhausted_retry_after"), -1)).toBe("Use 0 – 365 days.");
    expect(all).toHaveLength(48);
    expect(bestUnit(604_800)).toBe("days");
    expect(bestUnit(5400)).toBe("minutes");
  });
});

describe("schedule settings", () => {
  const spec = (key: string) => {
    const found = SETTING_GROUPS.flatMap((g) => g.specs).find((s) => s.key === key);
    if (!found) throw new Error(key);
    return found;
  };

  it("reads and writes clock times and UTC offsets", () => {
    expect(clockText(75)).toBe("01:15");
    expect(parseClock("18:30")).toBe(1110);
    expect(parseClock("24:00")).toBeNaN();
    expect(parseClock("6pm")).toBeNaN();
    expect(offsetText(120)).toBe("UTC+02:00");
    expect(offsetText(-330)).toBe("UTC−05:30");
    expect(parseOffset("+02:00")).toBe(120);
    expect(parseOffset("-5")).toBe(-300);
    expect(parseOffset("UTC−05:30")).toBe(-330);
    expect(parseOffset("noon")).toBeNaN();
  });

  it("mirrors the server ranges", () => {
    expect(rangeError(spec("window_start"), 1440)).not.toBeNull();
    expect(rangeError(spec("window_start"), 0)).toBeNull();
    expect(rangeError(spec("window_days"), 0)).not.toBeNull();
    expect(rangeError(spec("window_days"), 127)).toBeNull();
    expect(rangeError(spec("window_days"), 128)).not.toBeNull();
    expect(rangeError(spec("window_utc_offset"), 841)).not.toBeNull();
    expect(rangeError(spec("window_utc_offset"), -720)).toBeNull();
    expect(rangeError(spec("window_end"), NaN)).toBe("Enter a time like 18:30.");
  });

  it("saves a quiet-hours window and refuses an empty one", async () => {
    let body: unknown;
    let current = INST;
    mockApi({
      "GET /instances": () => ({ status: 200, body: [current] }),
      "PATCH /instances/{id}": (req) => {
        body = req.body;
        const patch = (req.body as { settings: Record<string, unknown> }).settings;
        current = { ...INST, settings: { ...INST.settings, ...patch } as typeof INST.settings };
        return { status: 200, body: current };
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Hunting window"), {
      target: { value: "never_within" },
    });
    fireEvent.change(screen.getByLabelText("Window starts"), { target: { value: "19:00" } });
    fireEvent.click(within(screen.getByRole("group", { name: "Days" })).getByLabelText("Sun"));
    fireEvent.change(screen.getByLabelText("Your time zone"), { target: { value: "+02:00" } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(body).toBeTruthy());
    expect(body).toEqual({
      settings: {
        window_mode: "never_within",
        window_start: 1140,
        window_days: 63,
        window_utc_offset: 120,
      },
    });

    fireEvent.change(screen.getByLabelText("Window ends"), { target: { value: "19:00" } });
    expect(
      await screen.findByText("The window must start and end at different times."),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save settings" }).hasAttribute("disabled")).toBe(
      true,
    );
  });
});

describe("Bazarr connection", () => {
  const withBazarr = (over: object = {}) =>
    instance({
      id: 7,
      name: "Movies",
      bazarr: {
        configured: true,
        base_url: "https://bazarr.example.com/",
        allow_http: false,
        api_key_set: true,
        version: "1.6.2",
        last_ok_at: Math.floor(Date.now() / 1000) - 60,
        ...over,
      },
    });
  const page = (path = "/instances/7") =>
    renderPage(<InstanceDetailPage />, { path, route: "/instances/:id" });

  it("offers to connect Bazarr, tests and saves with a write-only key", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "POST /instances/{id}/bazarr/test": { status: 200, body: { ok: true, version: "1.6.2" } },
      "PUT /instances/{id}/bazarr": {
        status: 200,
        body: { configured: true, allow_http: false, api_key_set: true },
      },
    });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Bazarr" }));
    const dialog = await screen.findByRole("dialog", { name: "Connect Bazarr" });
    expect(within(dialog).getByLabelText<HTMLInputElement>("Bazarr API key").type).toBe("password");

    // Nothing is sent while the form is incomplete.
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/Enter a URL starting with https/)).toBeTruthy();
    expect(api.find("PUT", "/instances/7/bazarr")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Bazarr URL"), {
      target: { value: "http://bazarr:6767" },
    });
    expect(await within(dialog).findByText(/Plain HTTP needs/)).toBeTruthy();
    fireEvent.click(within(dialog).getByLabelText("Allow plain HTTP"));
    fireEvent.change(within(dialog).getByLabelText("Bazarr API key"), {
      target: { value: "0123456789abcdef" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Test connection" }));
    expect(await within(dialog).findByText(/Connected · Bazarr 1\.6\.2/)).toBeTruthy();
    expect(api.find("POST", "/instances/7/bazarr/test")[0]?.body).toEqual({
      base_url: "http://bazarr:6767",
      allow_http: true,
      api_key: "0123456789abcdef",
    });

    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/7/bazarr")).toHaveLength(1));
    expect(api.find("PUT", "/instances/7/bazarr")[0]?.body).toEqual({
      base_url: "http://bazarr:6767",
      allow_http: true,
      api_key: "0123456789abcdef",
    });
  });

  it("shows a stored connection, never its key, and can test and remove it", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [withBazarr()] },
      "POST /instances/{id}/bazarr/test": { status: 200, body: { ok: true, version: "1.6.2" } },
      "DELETE /instances/{id}/bazarr": { status: 204 },
    });
    page();
    expect(await screen.findByText("https://bazarr.example.com/")).toBeTruthy();
    // The *arr key and Bazarr's: both write-only.
    expect(screen.getAllByText("stored (write-only)", { selector: "dd" })).toHaveLength(2);
    expect(screen.getByText("1.6.2")).toBeTruthy();
    expect(screen.getByText(/Working/)).toBeTruthy();

    // The *arr has a "Test connection" of its own; this is the one in the Bazarr card.
    const card = screen.getByRole("heading", { name: "Bazarr" }).parentElement as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Test connection" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/bazarr/test")).toHaveLength(1));
    // The stored key tests the stored URL: no key in the body.
    expect(api.find("POST", "/instances/7/bazarr/test")[0]?.body).toEqual({
      base_url: "https://bazarr.example.com/",
      allow_http: false,
    });

    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove connection" }));
    await waitFor(() => expect(api.find("DELETE", "/instances/7/bazarr")).toHaveLength(1));
  });

  it("asks for the key again when the URL changes and shows the last error", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [withBazarr({ last_error: "bazarr_auth_failed" })] },
    });
    page();
    expect(await screen.findByText("Bazarr rejected the API key.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit the Bazarr connection" });
    expect(within(dialog).getByLabelText<HTMLInputElement>("Bazarr API key").value).toBe("");
    fireEvent.change(within(dialog).getByLabelText("Bazarr URL"), {
      target: { value: "https://other.example.com" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(
      await within(dialog).findByText("Changing the URL needs the API key again."),
    ).toBeTruthy();
  });

  it("lets Bazarr be chosen for subtitles only once it is connected", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    page("/instances/7?tab=settings");
    const choice = await screen.findByLabelText("Subtitle-only findings");
    const option = within(choice).getByRole("option", { name: /Bazarr/ }) as HTMLOptionElement;
    expect(option.disabled).toBe(true);
    expect(option.textContent).toContain("connect Bazarr first");
  });

  it("enables the choice once connected", async () => {
    mockApi({ "GET /instances": { status: 200, body: [withBazarr()] } });
    page("/instances/7?tab=settings");
    const choice = await screen.findByLabelText("Subtitle-only findings");
    const option = within(choice).getByRole("option", { name: /Bazarr/ }) as HTMLOptionElement;
    expect(option.disabled).toBe(false);
  });
});

describe("assignments", () => {
  it("keeps the saved note after the save refreshes the assignments", async () => {
    const target = { id: 1, name: "German household" };
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [{ ...target, definition: {}, used_by: 0 }] },
      "PUT /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: 1, overrides: [] },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Default target"), { target: { value: "1" } });
    expect(screen.getByText("Unsaved changes")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save assignments" }));
    await waitFor(() => expect(api.find("PUT", "/instances/7/assignments")).toHaveLength(1));
    expect(await screen.findByText("Assignments saved. Findings are re-evaluated.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByText("Assignments saved. Findings are re-evaluated.")).toBeTruthy();
    expect((screen.getByLabelText("Default target") as HTMLSelectElement).value).toBe("1");
  });
});
