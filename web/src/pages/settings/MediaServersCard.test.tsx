import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { MediaServersCard } from "./MediaServersCard";

const SERVER = {
  id: 3,
  name: "Living room",
  kind: "jellyfin",
  summary: "jelly.lan",
  enabled: true,
  allow_http: false,
  refreshed: 12,
  not_found: 2,
  last_ok_at: null,
  last_error: "auth_failed",
  last_error_at: 100,
  created_at: 1,
  updated_at: 1,
};

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("Media servers card", () => {
  it("adds a server and sends the address and key once", async () => {
    let saved: unknown[] = [];
    const api = mockApi({
      "GET /media-servers": () => ({ status: 200, body: saved }),
      "POST /media-servers": () => {
        saved = [SERVER];
        return { status: 201, body: SERVER };
      },
    });
    renderPage(<MediaServersCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add server/ }));
    const dialog = screen.getByRole("dialog");
    type("Name", "Living room");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add server" }));
    expect(await within(dialog).findByText(/Enter the full address/)).toBeTruthy();
    expect(api.find("POST", "/media-servers")).toEqual([]);
    type("Address", "http://jelly.lan:8096");
    expect(await within(dialog).findByText(/allow plain http/)).toBeTruthy();
    type("Address", "https://jelly.lan/?api_key=1");
    expect(await within(dialog).findByText(/Leave out the \?query/)).toBeTruthy();
    type("Address", "https://jelly.lan");
    type("API key", "k e y");
    expect(await within(dialog).findByText(/without spaces/)).toBeTruthy();
    type("API key", " key-1 ");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add server" }));
    await waitFor(() => expect(api.find("POST", "/media-servers")).toHaveLength(1));
    expect(api.find("POST", "/media-servers")[0]?.body).toEqual({
      name: "Living room",
      kind: "jellyfin",
      enabled: true,
      allow_http: false,
      config: { url: "https://jelly.lan", token: "key-1" },
    });
    expect(await screen.findByRole("table", { name: "Media servers" })).toBeTruthy();
  });

  it("asks for the token of a Plex server by its name", async () => {
    mockApi({ "GET /media-servers": { status: 200, body: [] } });
    renderPage(<MediaServersCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add server/ }));
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "plex" } });
    expect(screen.getByLabelText("Token")).toBeTruthy();
  });

  it("keeps the stored settings on an edit that types none, and says why the last round failed", async () => {
    const api = mockApi({
      "GET /media-servers": { status: 200, body: [SERVER] },
      "PUT /media-servers/3": { status: 200, body: SERVER },
    });
    renderPage(<MediaServersCard />);
    expect(await screen.findByText(/Failed: it refused the key/)).toBeTruthy();
    expect(screen.getByText("12 told, 2 not found")).toBeTruthy();
    expect(screen.queryByText(/token|key-1/i)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText(/never shown again/)).toBeTruthy();
    expect((within(dialog).getByLabelText("Kind") as HTMLSelectElement).disabled).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/media-servers/3")).toHaveLength(1));
    expect(api.find("PUT", "/media-servers/3")[0]?.body).not.toHaveProperty("config");
  });

  it("shows what a test found", async () => {
    mockApi({
      "GET /media-servers": { status: 200, body: [SERVER] },
      "POST /media-servers/3/test": {
        status: 200,
        body: { ok: false, code: "unreachable", message: "The server could not be reached." },
      },
    });
    renderPage(<MediaServersCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    expect(await screen.findByText("The server could not be reached.")).toBeTruthy();
  });
});
