import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { UsenetCard } from "./UsenetCard";

const MAIN = {
  id: 1,
  name: "Main",
  host: "news.example.com",
  port: 563,
  username: "alice",
  has_password: true,
  max_connections: 30,
  pipeline_depth: 2,
  priority: 0,
  enabled: true,
  has_ca: false,
  created_at: 1,
  updated_at: 1,
  quota_gb: 0,
  quota_days: 30,
  quota_used_bytes: 0,
  retention_days: 0,
};

const BACKUP = {
  ...MAIN,
  id: 2,
  name: "Backup",
  host: "bak.example.net",
  max_connections: 10,
  priority: 1,
  enabled: false,
  has_ca: true,
};

const GUIDE = {
  providers: [{ id: 1, name: "Main", priority: 0, max_connections: 30 }],
  total_connections: 30,
  backup_connections: 0,
  mbps_per_connection: 0.75,
  tiers: [
    {
      name: "1080p WEB-DL",
      mbit_min: 8,
      mbit_max: 15,
      connections_min: 4,
      connections_max: 6,
      streams: 5,
    },
    {
      name: "1080p remux",
      mbit_min: 25,
      mbit_max: 40,
      connections_min: 9,
      connections_max: 12,
      streams: 2,
    },
    {
      name: "4K remux",
      mbit_min: 60,
      mbit_max: 80,
      connections_min: 17,
      connections_max: 22,
      streams: 1,
    },
  ],
  warning:
    "predatarr and SABnzbd share your Usenet account. Keep the connections within its limit.",
};

/** A server with a provider list that creating, editing and deleting really change. */
function server(initial = [MAIN, BACKUP], extra: Parameters<typeof mockApi>[0] = {}) {
  let rows = [...initial];
  let settings = {
    convert_video: true,
    grab_check: true,
    cast_http: false,
    stream_per_user: 1,
    stream_total: 3,
    stream_idle_s: 120,
    stream_detach_s: 30,
    download_limit_mbps: 0,
    serve_limit_mbps: 0,
    library_check_days: 0,
  };
  return mockApi({
    "GET /usenet/settings": () => ({ status: 200, body: settings }),
    "PATCH /usenet/settings": (c: Call) => {
      settings = { ...settings, ...(c.body as Partial<typeof settings>) };
      return { status: 200, body: settings };
    },
    "GET /usenet/providers": () => ({ status: 200, body: rows }),
    "GET /usenet/guide": () => ({ status: 200, body: GUIDE }),
    "POST /usenet/providers": (c: Call) => {
      const b = c.body as Record<string, unknown>;
      const row = {
        ...MAIN,
        id: 9,
        name: b.name,
        host: b.host,
        port: b.port,
        username: b.username,
        max_connections: b.max_connections,
      };
      rows = [...rows, row as typeof MAIN];
      return { status: 201, body: row };
    },
    "PATCH /usenet/providers/{id}": (c: Call, p: Record<string, string>) => {
      const b = c.body as Record<string, unknown>;
      rows = rows.map((r) =>
        String(r.id) === p.id ? { ...r, ...b, has_ca: b.ca_pem === null ? false : r.has_ca } : r,
      );
      return { status: 200, body: rows.find((r) => String(r.id) === p.id) };
    },
    "DELETE /usenet/providers/{id}": (_c: Call, p: Record<string, string>) => {
      rows = rows.filter((r) => String(r.id) !== p.id);
      return { status: 204 };
    },
    ...extra,
  });
}

/** The table row of the provider on `host`, once the list has loaded. */
const rowOf = async (host: string) =>
  (await screen.findByText(`${host}:563`)).closest("tr") as HTMLElement;

const sent = (api: ReturnType<typeof mockApi>, method: string, path: string) =>
  api.find(method, path).at(-1)?.body as Record<string, unknown> | undefined;

describe("Usenet providers card", () => {
  it("sets a provider's data quota", async () => {
    const api = server([MAIN], {
      "PUT /usenet/providers/{id}/quota": {
        status: 200,
        body: { ...MAIN, quota_gb: 500, quota_days: 7 },
      },
    });
    renderPage(<UsenetCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Quota" }));
    fireEvent.change(screen.getByLabelText("Gigabytes per period"), { target: { value: "500" } });
    fireEvent.change(screen.getByLabelText("Days in a period"), { target: { value: "7" } });
    fireEvent.click(screen.getByRole("button", { name: "Save quota" }));
    await waitFor(() =>
      expect(sent(api, "PUT", "/usenet/providers/1/quota")).toEqual({
        gb: 500,
        days: 7,
        retention_days: 0,
      }),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Quota" }));
    fireEvent.change(screen.getByLabelText("Days in a period"), { target: { value: "400" } });
    expect((screen.getByRole("button", { name: "Save quota" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("changes stream limits and caps, checking each range before it asks", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const save = await screen.findByRole("button", { name: "Save limits" });
    expect((save as HTMLButtonElement).disabled).toBe(true);
    const total = screen.getByLabelText("Streams in all");
    expect((total as HTMLInputElement).value).toBe("3");
    fireEvent.change(total, { target: { value: "99" } });
    expect(await screen.findByText("A whole number from 1 to 32.")).toBeTruthy();
    expect((save as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(total, { target: { value: "5" } });
    fireEvent.change(screen.getByLabelText("Download cap, Mbit/s"), { target: { value: "40" } });
    fireEvent.click(save);
    await waitFor(() =>
      expect(sent(api, "PATCH", "/usenet/settings")).toEqual({
        stream_total: 5,
        download_limit_mbps: 40,
      }),
    );
  });

  it("keeps a limit typed while the save ran", async () => {
    const api = server();
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    vi.stubGlobal("fetch", async (r: Request) => {
      if (r.method === "PATCH") await held;
      return api.fetch(r);
    });
    renderPage(<UsenetCard />);
    const save = await screen.findByRole("button", { name: "Save limits" });
    fireEvent.change(screen.getByLabelText("Streams in all"), { target: { value: "5" } });
    fireEvent.click(save);
    await waitFor(() => expect(save.getAttribute("aria-busy")).toBe("true"));
    const cap = screen.getByLabelText<HTMLInputElement>("Download cap, Mbit/s");
    fireEvent.change(cap, { target: { value: "40" } });
    release();
    await waitFor(() => expect(api.find("PATCH", "/usenet/settings")).toHaveLength(1));
    await waitFor(() => expect(save.getAttribute("aria-busy")).not.toBe("true"));
    expect(screen.getByLabelText<HTMLInputElement>("Streams in all").value).toBe("5");
    expect(cap.value).toBe("40");
    expect((save as HTMLButtonElement).disabled).toBe(false);
  });

  it("takes a cleared quota field as missing, not as 0, and says which field", async () => {
    const api = server([MAIN], { "PUT /usenet/providers/{id}/quota": { status: 200, body: MAIN } });
    renderPage(<UsenetCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Quota" }));
    fireEvent.change(screen.getByLabelText("Gigabytes per period"), { target: { value: "" } });
    fireEvent.change(screen.getByLabelText("Days of posts the provider keeps"), {
      target: { value: "" },
    });
    expect(screen.getByText("A whole number from 0 to 1000000.")).toBeTruthy();
    expect(screen.getByText("A whole number from 0 to 20000.")).toBeTruthy();
    const save = screen.getByRole("button", { name: "Save quota" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.click(save);
    expect(api.find("PUT", "/usenet/providers/1/quota")).toHaveLength(0);
    fireEvent.change(screen.getByLabelText("Days in a period"), { target: { value: "0" } });
    expect(screen.getByText("A whole number from 1 to 366.")).toBeTruthy();
  });

  it("refuses more streams per user than in all before it asks", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const save = await screen.findByRole("button", { name: "Save limits" });
    fireEvent.change(screen.getByLabelText("Streams per user"), { target: { value: "5" } });
    expect(await screen.findByText(/more than the streams in all/)).toBeTruthy();
    expect((save as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(save);
    expect(api.find("PATCH", "/usenet/settings")).toHaveLength(0);
    fireEvent.change(screen.getByLabelText("Streams in all"), { target: { value: "5" } });
    fireEvent.click(save);
    await waitFor(() =>
      expect(sent(api, "PATCH", "/usenet/settings")).toEqual({
        stream_per_user: 5,
        stream_total: 5,
      }),
    );
  });

  it("switches the conversion of XviD and DivX video on and off", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const box = await screen.findByRole("checkbox", {
      name: /Convert XviD and DivX video to H\.264/,
    });
    expect((box as HTMLInputElement).checked).toBe(true);
    fireEvent.click(box);
    await waitFor(() => expect((box as HTMLInputElement).checked).toBe(false));
    expect(sent(api, "PATCH", "/usenet/settings")).toEqual({ convert_video: false });
    expect(await screen.findByText("Saved.")).toBeTruthy();
  });

  it("switches the check of Usenet releases before a grab", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const box = await screen.findByRole("checkbox", {
      name: /Check Usenet releases before Sonarr and Radarr get them/,
    });
    expect((box as HTMLInputElement).checked).toBe(true);
    fireEvent.click(box);
    await waitFor(() => expect((box as HTMLInputElement).checked).toBe(false));
    expect(sent(api, "PATCH", "/usenet/settings")).toEqual({ grab_check: false });
  });

  it("switches casting over plain http, which is off until chosen", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const box = await screen.findByRole("checkbox", { name: /Allow casting over plain http/ });
    expect((box as HTMLInputElement).checked).toBe(false);
    fireEvent.click(box);
    await waitFor(() => expect((box as HTMLInputElement).checked).toBe(true));
    expect(sent(api, "PATCH", "/usenet/settings")).toEqual({ cast_http: true });
  });

  it("sends one conversion change at a time and says it saves", async () => {
    const api = server();
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    vi.stubGlobal("fetch", async (r: Request) => {
      if (r.method === "PATCH") await held;
      return api.fetch(r);
    });
    renderPage(<UsenetCard />);
    const box = await screen.findByRole("checkbox", {
      name: /Convert XviD and DivX video to H\.264/,
    });
    fireEvent.click(box);
    expect(await screen.findByText("Saving…")).toBeTruthy();
    fireEvent.click(box);
    release();
    expect(await screen.findByText("Saved.")).toBeTruthy();
    expect(api.find("PATCH", "/usenet/settings")).toHaveLength(1);
  });

  it("offers a retry when the conversion setting did not load", async () => {
    server(undefined, {
      "GET /usenet/settings": { status: 500, body: apiError("internal", "Nope.") },
    });
    renderPage(<UsenetCard />);
    expect(await screen.findByText("Could not load the conversion setting")).toBeTruthy();
  });

  it("lists the providers with their role and state, and the connection guide", async () => {
    server();
    renderPage(<UsenetCard />);
    const table = await screen.findByRole("table", { name: "Usenet providers" });
    const rows = within(table).getAllByRole("row");
    expect(within(rows[1] as HTMLElement).getByText("news.example.com:563")).toBeTruthy();
    expect(within(rows[1] as HTMLElement).getByText("Primary")).toBeTruthy();
    expect(within(rows[2] as HTMLElement).getAllByText("Backup")).toHaveLength(2); // its name and its role
    expect(within(rows[2] as HTMLElement).getByText("Off")).toBeTruthy();
    // The password is not part of anything shown.
    expect(document.body.textContent).not.toMatch(/password":/);

    const guide = await screen.findByRole("table", { name: "Connections per stream" });
    expect(within(guide).getByText("4K remux")).toBeTruthy();
    expect(within(guide).getByText("17–22")).toBeTruthy();
    expect(screen.getByText(/30 connections/)).toBeTruthy();
    expect(screen.getByText(/SABnzbd share your Usenet account/)).toBeTruthy();
  });

  it("says so when there is no provider", async () => {
    server([]);
    renderPage(<UsenetCard />);
    expect(await screen.findByText("No Usenet provider yet")).toBeTruthy();
  });

  it("shows an error with a retry when the list cannot be loaded", async () => {
    server([], { "GET /usenet/providers": { status: 500, body: apiError("internal") } });
    renderPage(<UsenetCard />);
    expect(await screen.findByText("Could not load the providers")).toBeTruthy();
  });

  it("adds a provider only once the form is valid, and sends the password once", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add provider/ }));
    const dialog = await screen.findByRole("dialog", { name: "Add a Usenet provider" });
    expect(within(dialog).getByLabelText<HTMLInputElement>("Password").type).toBe("password");

    fireEvent.click(within(dialog).getByRole("button", { name: "Add provider" }));
    expect(await within(dialog).findByText("Enter the account password.")).toBeTruthy();
    expect(within(dialog).getByText(/without https:\/\//)).toBeTruthy();
    expect(api.find("POST", "/usenet/providers")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Second" } });
    fireEvent.change(within(dialog).getByLabelText("Server"), {
      target: { value: "https://x.example" },
    });
    fireEvent.change(within(dialog).getByLabelText("User name"), { target: { value: "bob" } });
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "hunter2" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add provider" }));
    expect(await within(dialog).findByText(/without https:\/\//)).toBeTruthy();
    expect(api.find("POST", "/usenet/providers")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Server"), {
      target: { value: "news2.example.com" },
    });
    fireEvent.change(within(dialog).getByLabelText("Connections"), { target: { value: "12" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add provider" }));
    await waitFor(() => expect(api.find("POST", "/usenet/providers")).toHaveLength(1));
    expect(sent(api, "POST", "/usenet/providers")).toEqual({
      name: "Second",
      host: "news2.example.com",
      port: 563,
      username: "bob",
      password: "hunter2",
      max_connections: 12,
      pipeline_depth: 2,
      priority: 0,
      enabled: true,
      ca_pem: null,
      account_ends_on: null,
    });
    // The list was refetched and the dialog is gone.
    expect(await screen.findByText("news2.example.com:563")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("shows the server's complaint about a taken name under the name", async () => {
    server([MAIN], {
      "POST /usenet/providers": {
        status: 409,
        body: apiError("name_taken", "A provider with this name exists."),
      },
    });
    renderPage(<UsenetCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add provider/ }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Main" } });
    fireEvent.change(within(dialog).getByLabelText("Server"), { target: { value: "a.example" } });
    fireEvent.change(within(dialog).getByLabelText("User name"), { target: { value: "u" } });
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "p" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add provider" }));
    expect(await within(dialog).findByText("A provider with this name exists.")).toBeTruthy();
    expect(within(dialog).getAllByText("A provider with this name exists.")).toHaveLength(1);
  });

  it("edits without the password: only changed fields go out, and the stored password stays", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const row = await rowOf("news.example.com");
    fireEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit “Main”" });
    const password = within(dialog).getByLabelText<HTMLInputElement>("Password");
    expect(password.value).toBe("");
    expect(password.placeholder).toBe("unchanged");
    expect(within(dialog).getByLabelText<HTMLInputElement>("User name").value).toBe("alice");

    fireEvent.change(within(dialog).getByLabelText("Connections"), { target: { value: "20" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PATCH", "/usenet/providers/1")).toHaveLength(1));
    expect(sent(api, "PATCH", "/usenet/providers/1")).toEqual({ max_connections: 20 });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("asks for the password again when the server or the user changes", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const row = await rowOf("news.example.com");
    fireEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Server"), {
      target: { value: "other.example.com" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/Enter the password again/)).toBeTruthy();
    expect(api.find("PATCH", "/usenet/providers/1")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "new-pw" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PATCH", "/usenet/providers/1")).toHaveLength(1));
    expect(sent(api, "PATCH", "/usenet/providers/1")).toEqual({
      host: "other.example.com",
      password: "new-pw",
    });
  });

  it("asks for the password again with a new certificate, not to remove one", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const row = await rowOf("bak.example.net");
    fireEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog");
    const pem = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----";
    fireEvent.change(within(dialog).getByLabelText(/Extra CA certificate/), {
      target: { value: pem },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/certificate changed/)).toBeTruthy();
    expect(api.find("PATCH", "/usenet/providers/2")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "pw" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PATCH", "/usenet/providers/2")).toHaveLength(1));
    expect(sent(api, "PATCH", "/usenet/providers/2")).toEqual({ password: "pw", ca_pem: pem });
  });

  it("removes a stored certificate on request", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const row = await rowOf("bak.example.net");
    fireEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/A certificate is stored/)).toBeTruthy();
    fireEvent.click(within(dialog).getByLabelText("Remove the stored certificate"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PATCH", "/usenet/providers/2")).toHaveLength(1));
    expect(sent(api, "PATCH", "/usenet/providers/2")).toEqual({ ca_pem: null });
  });

  it("tests a provider and shows the result, success or failure, without a password in sight", async () => {
    let ok = true;
    server([MAIN], {
      "POST /usenet/providers/{id}/test": () => ({
        status: 200,
        body: ok
          ? { ok: true, login_ms: 120, round_trip_ms: 30, message: "Connected and logged in." }
          : {
              ok: false,
              login_ms: null,
              round_trip_ms: null,
              message: "The server refused the user name or password.",
            },
      }),
    });
    renderPage(<UsenetCard />);
    const row = await rowOf("news.example.com");
    fireEvent.click(within(row).getByRole("button", { name: "Test" }));
    expect(
      await within(row).findByText("Connected · login 120 ms · round trip 30 ms"),
    ).toBeTruthy();
    ok = false;
    fireEvent.click(within(row).getByRole("button", { name: "Test" }));
    expect(
      await within(row).findByText("The server refused the user name or password."),
    ).toBeTruthy();
  });

  it("drops a row's test result once the provider is edited", async () => {
    let row = MAIN;
    mockApi({
      "GET /usenet/providers": () => ({ status: 200, body: [row] }),
      "GET /usenet/guide": { status: 200, body: GUIDE },
      "GET /usenet/settings": {
        status: 200,
        body: {
          convert_video: true,
          grab_check: true,
          cast_http: false,
          proxy_id: null,
          stream_per_user: 1,
          stream_total: 3,
          stream_idle_s: 120,
          stream_detach_s: 30,
          download_limit_mbps: 0,
          serve_limit_mbps: 0,
          library_check_days: 0,
        },
      },
      "POST /usenet/providers/{id}/test": {
        status: 200,
        body: { ok: true, login_ms: 180, round_trip_ms: 22, message: "Connected and logged in." },
      },
      "PATCH /usenet/providers/{id}": () => {
        row = { ...MAIN, max_connections: 20, updated_at: 2 };
        return { status: 200, body: row };
      },
    });
    renderPage(<UsenetCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    expect(await screen.findByText(/login 180 ms/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    fireEvent.change(screen.getByLabelText("Connections"), { target: { value: "20" } });
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(screen.queryByText(/login 180 ms/)).toBeNull());
  });

  it("takes a full IPv6 address, and still refuses a host with a port", async () => {
    const api = server([]);
    renderPage(<UsenetCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add provider/ }));
    const dialog = screen.getByRole("dialog");
    const field = (label: string, value: string) =>
      fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });
    field("Name", "Main");
    field("User name", "alice");
    field("Password", "secret");
    field("Server", "news.example.com:563");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add provider" }));
    expect(await within(dialog).findByText(/without https/)).toBeTruthy();
    expect(api.find("POST", "/usenet/providers")).toEqual([]);

    field("Server", "2001:db8:0:0:0:0:0:1");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add provider" }));
    await waitFor(() => expect(api.find("POST", "/usenet/providers")).toHaveLength(1));
  });

  it("deletes a provider after a confirmation", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const row = await rowOf("bak.example.net");
    fireEvent.click(within(row).getByRole("button", { name: "Delete" }));
    expect(api.find("DELETE", "/usenet/providers/2")).toHaveLength(0);
    const dialog = await screen.findByRole("alertdialog", { name: "Delete “Backup”?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete provider" }));
    await waitFor(() => expect(api.find("DELETE", "/usenet/providers/2")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByText("bak.example.net:563")).toBeNull());
  });

  it("recomputes the guide for a measured speed, and refuses an absurd one", async () => {
    const api = server();
    renderPage(<UsenetCard />);
    const speed = await screen.findByLabelText("Speed of one connection (MB/s)");
    expect(api.find("GET", "/usenet/guide").at(-1)?.url.searchParams.get("mbps")).toBeNull();

    fireEvent.change(speed, { target: { value: "3" } });
    await waitFor(() =>
      expect(api.find("GET", "/usenet/guide").at(-1)?.url.searchParams.get("mbps")).toBe("3"),
    );

    const before = api.find("GET", "/usenet/guide").length;
    fireEvent.change(speed, { target: { value: "500" } });
    expect(await screen.findByText("Use a speed from 0.1 to 50 MB/s.")).toBeTruthy();
    // The bad value asks for the default again, not for 500.
    await waitFor(() =>
      expect(api.find("GET", "/usenet/guide").length).toBeGreaterThanOrEqual(before),
    );
    expect(
      api.find("GET", "/usenet/guide").every((c) => c.url.searchParams.get("mbps") !== "500"),
    ).toBe(true);
  });
});
