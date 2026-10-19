import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { instance } from "../../test/fixtures";
import { renderPage } from "../../test/render";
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
    expect(await screen.findByText("Must be 1 – 20.")).toBeTruthy();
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
    expect(all).toHaveLength(38);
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
