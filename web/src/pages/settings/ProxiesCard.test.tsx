import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { ProxiesCard } from "./ProxiesCard";

const PROXY = {
  id: 3,
  name: "VPN gateway",
  scheme: "socks5h",
  host: "proxy.lan",
  port: 1080,
  username: "bob",
  has_password: true,
  created_at: 1,
  updated_at: 1,
  last_test_at: null,
  last_test_ok: null,
  last_exit_ip: null,
  indexers: 2,
  usenet: false,
  notify_channels: 0,
  download_clients: 0,
  backup_id: null,
  backup_for: 0,
  on_backup: false,
};

const SETTINGS = { convert_video: true, grab_check: true, cast_http: false, proxy_id: null };
const WORKS = { ok: true, message: "Connected.", exit_ip: "198.51.100.7", latency_ms: 42 };

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("Proxies card", () => {
  it("takes a VPN as a config, with no host, and tests it before it is saved", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "POST /proxies/test": { status: 200, body: WORKS },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add proxy/ }));
    const dialog = screen.getByRole("dialog");
    type("Name", "Tunnel");
    type("Type", "wireguard");
    expect(screen.queryByLabelText("Host")).toBeNull();
    expect(screen.queryByLabelText("Password")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Test" }));
    expect(await within(dialog).findByText("Paste the config, or choose its file.")).toBeTruthy();
    expect(api.find("POST", "/proxies/test")).toEqual([]);
    type("WireGuard config", "[Interface]");
    fireEvent.click(within(dialog).getByRole("button", { name: "Test" }));
    expect(await within(dialog).findByText("198.51.100.7")).toBeTruthy();
    expect(api.find("POST", "/proxies/test")[0]?.body).toEqual({
      scheme: "wireguard",
      config: "[Interface]",
    });
    type("Type", "openvpn");
    expect(screen.getByLabelText("OpenVPN config")).toBeTruthy();
    expect(screen.getByLabelText("User (optional)")).toBeTruthy();
  });

  it("keeps a stored VPN config unless a new one is pasted", async () => {
    const VPN = { ...PROXY, scheme: "openvpn", host: "2001:db8::1", port: 1194 };
    const api = mockApi({
      "GET /proxies": { status: 200, body: [VPN] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "PUT /proxies/3": { status: 200, body: VPN },
    });
    renderPage(<ProxiesCard />);
    expect(await screen.findByText("openvpn://[2001:db8::1]:1194")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText(/A config is stored/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/proxies/3").length).toBe(1));
    expect(api.find("PUT", "/proxies/3")[0]?.body).toEqual({
      name: "VPN gateway",
      scheme: "openvpn",
      username: "bob",
      backup_id: null,
    });
  });

  it("tests a form before it is saved, then saves it", async () => {
    let saved: unknown[] = [];
    const api = mockApi({
      "GET /proxies": () => ({ status: 200, body: saved }),
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "POST /proxies/test": { status: 200, body: WORKS },
      "POST /proxies": () => {
        saved = [PROXY];
        return { status: 201, body: PROXY };
      },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add proxy/ }));
    const dialog = screen.getByRole("dialog");
    type("Name", "VPN gateway");
    type("Host", "proxy.lan");
    type("User (optional)", "bob");
    type("Password", "hunter2");
    fireEvent.click(within(dialog).getByRole("button", { name: "Test" }));
    expect(await within(dialog).findByText("198.51.100.7")).toBeTruthy();
    expect(api.find("POST", "/proxies/test")[0]?.body).toEqual({
      scheme: "socks5h",
      host: "proxy.lan",
      port: 1080,
      username: "bob",
      password: "hunter2",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add proxy" }));
    expect(await screen.findByRole("cell", { name: /^VPN gateway/ })).toBeTruthy();
    expect(screen.getByRole("cell", { name: "2 indexers" })).toBeTruthy();
    expect(api.find("POST", "/proxies")[0]?.body).toMatchObject({ name: "VPN gateway" });
  });

  it("changes the default port with the type, but not a typed one", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add proxy/ }));
    const port = screen.getByLabelText<HTMLInputElement>("Port");
    type("Type", "http");
    expect(port.value).toBe("3128");
    expect(screen.getByText(/in the clear/)).toBeTruthy();
    type("Port", "8888");
    type("Type", "https");
    expect(port.value).toBe("8888");
  });

  it("checks the form first and sends nothing", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add proxy/ }));
    type("Password", "hunter2");
    type("Port", "70000");
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Test" }));
    expect(await screen.findByText("Use a port from 1 to 65535.")).toBeTruthy();
    expect(screen.getByText("A password needs a user.")).toBeTruthy();
    expect(api.find("POST", "/proxies/test")).toHaveLength(0);
  });

  it("tests a saved proxy from its row and says what failed", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "POST /proxies/test": {
        status: 200,
        body: { ok: false, code: "proxy_auth_failed", message: "The proxy refused the user." },
      },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    expect(await screen.findByText("The proxy refused the user.")).toBeTruthy();
    expect(api.find("POST", "/proxies/test")[0]?.body).toEqual({ id: 3 });
  });

  it("drops a row's test result once the proxy is edited, as the server does", async () => {
    let row = PROXY;
    mockApi({
      "GET /proxies": () => ({ status: 200, body: [row] }),
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "POST /proxies/test": { status: 200, body: WORKS },
      "PUT /proxies/{id}": () => {
        row = { ...PROXY, host: "other.lan", updated_at: 2 };
        return { status: 200, body: row };
      },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    expect(await screen.findByText("198.51.100.7")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    type("Host", "other.lan");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Not tested")).toBeTruthy();
    expect(screen.queryByText("198.51.100.7")).toBeNull();
  });

  it("reads a config file picked again, as the control holds on to none", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add proxy/ }));
    type("Type", "wireguard");
    const input = screen.getByLabelText<HTMLInputElement>("Or choose its file");
    const emptied = vi.spyOn(input, "value", "set");
    const file = new File(["[Interface]"], "wg.conf");
    fireEvent.change(input, { target: { files: [file] } });
    await waitFor(() =>
      expect(screen.getByLabelText<HTMLTextAreaElement>("WireGuard config").value).toBe(
        "[Interface]",
      ),
    );
    expect(emptied).toHaveBeenCalledWith("");
  });

  it("refuses a config file over 64 KiB without reading it into the form", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add proxy/ }));
    type("Type", "wireguard");
    const big = new File(["x".repeat(64 * 1024 + 1)], "big.conf");
    fireEvent.change(screen.getByLabelText("Or choose its file"), { target: { files: [big] } });
    expect(await screen.findByText("A config is at most 64 KiB.")).toBeTruthy();
    expect(screen.getByLabelText<HTMLTextAreaElement>("WireGuard config").value).toBe("");
  });

  it("sends all Usenet traffic through a chosen proxy, and back", async () => {
    let proxy_id: number | null = null;
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "GET /usenet/settings": () => ({ status: 200, body: { ...SETTINGS, proxy_id } }),
      "PATCH /usenet/settings": (call) => {
        proxy_id = (call.body as { proxy_id: number | null }).proxy_id;
        return { status: 200, body: { ...SETTINGS, proxy_id } };
      },
    });
    renderPage(<ProxiesCard />);
    const group = await screen.findByRole("group", { name: "Usenet traffic" });
    fireEvent.click(await within(group).findByRole("radio", { name: /VPN gateway/ }));
    await waitFor(() =>
      expect(api.find("PATCH", "/usenet/settings")[0]?.body).toEqual({ proxy_id: 3 }),
    );
    fireEvent.click(within(group).getByRole("radio", { name: "Direct" }));
    await waitFor(() =>
      expect(api.find("PATCH", "/usenet/settings")[1]?.body).toEqual({ proxy_id: null }),
    );
  });

  it("says when a proxy in use cannot be deleted", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "DELETE /proxies/{id}": {
        status: 409,
        body: apiError("proxy_in_use", "Something still goes through this proxy."),
      },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete proxy" }));
    expect(await screen.findByText(/Something still goes through this proxy/)).toBeTruthy();
  });
});

describe("what a proxy carries", () => {
  it("names notification channels and download clients, which also keep it from going", async () => {
    mockApi({
      "GET /proxies": {
        status: 200,
        body: [{ ...PROXY, indexers: 0, notify_channels: 1, download_clients: 2 }],
      },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    expect(await screen.findByText("1 notification channel, 2 download clients")).toBeTruthy();
    expect(screen.queryByText("Nothing yet")).toBeNull();
  });
});

describe("a backup VPN", () => {
  const MAIN = { ...PROXY, id: 4, name: "Main", scheme: "wireguard", username: null };
  const SPARE = { ...MAIN, id: 5, name: "Spare", scheme: "openvpn", indexers: 0, backup_for: 1 };

  it("offers the other VPNs, and only those, and sends the choice", async () => {
    const api = mockApi({
      "GET /proxies": { status: 200, body: [PROXY, MAIN, SPARE] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
      "PUT /proxies/4": { status: 200, body: { ...MAIN, backup_id: 5 } },
    });
    renderPage(<ProxiesCard />);
    const row = await screen.findByRole("row", { name: /^Main/ });
    fireEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const pick = screen.getByLabelText<HTMLSelectElement>("Backup VPN");
    expect([...pick.options].map((o) => o.text)).toEqual(["None", "Spare"]);
    type("Backup VPN", "5");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/proxies/4").length).toBe(1));
    expect(api.find("PUT", "/proxies/4")[0]?.body).toEqual({
      name: "Main",
      scheme: "wireguard",
      backup_id: 5,
    });
  });

  it("names the backup in the list, and says while it is in use", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [{ ...MAIN, backup_id: 5, on_backup: true }, SPARE] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    expect(await screen.findByText(/Backup: Spare/)).toBeTruthy();
    expect(screen.getByText("In use now")).toBeTruthy();
    expect(screen.getByRole("cell", { name: "backup of 1 VPN" })).toBeTruthy();
  });

  it("is not offered for a plain proxy", async () => {
    mockApi({
      "GET /proxies": { status: 200, body: [PROXY] },
      "GET /usenet/settings": { status: 200, body: SETTINGS },
    });
    renderPage(<ProxiesCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    expect(screen.queryByLabelText("Backup VPN")).toBeNull();
  });
});
