import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { DownloadClientsCard } from "./DownloadClientsCard";

const CLIENT = {
  id: 4,
  name: "SAB",
  kind: "sabnzbd",
  base_url: "http://sab.lan:8080/",
  allow_http: true,
  username: null,
  category: "tv",
  enabled: true,
  proxy_id: null,
  last_sent_at: null,
  last_error: "auth_failed",
  last_error_at: 100,
  created_at: 1,
  updated_at: 1,
};

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("Download clients card", () => {
  it("adds a SABnzbd client and sends the key once", async () => {
    let saved: unknown[] = [];
    const api = mockApi({
      "GET /download-clients": () => ({ status: 200, body: saved }),
      "GET /proxies": { status: 200, body: [] },
      "POST /download-clients": () => {
        saved = [CLIENT];
        return { status: 201, body: CLIENT };
      },
    });
    renderPage(<DownloadClientsCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add client/ }));
    const dialog = screen.getByRole("dialog");
    type("Name", "SAB");
    type("Address", "http://sab.lan:8080");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add client" }));
    expect(await within(dialog).findByText(/allow plain http/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: /Allow plain http/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Add client" }));
    expect(await within(dialog).findByText(/Enter the API key/)).toBeTruthy();
    expect(api.find("POST", "/download-clients")).toEqual([]);
    type("API key", "k-123");
    type("Category (optional)", "tv");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add client" }));
    await waitFor(() => expect(api.find("POST", "/download-clients")).toHaveLength(1));
    expect(api.find("POST", "/download-clients")[0]?.body).toEqual({
      name: "SAB",
      kind: "sabnzbd",
      base_url: "http://sab.lan:8080",
      allow_http: true,
      username: null,
      category: "tv",
      enabled: true,
      proxy_id: null,
      secret: "k-123",
    });
    expect(await screen.findByRole("table", { name: "Download clients" })).toBeTruthy();
  });

  it("keeps the stored key on an edit, but asks for it again when the address moves", async () => {
    const api = mockApi({
      "GET /download-clients": { status: 200, body: [CLIENT] },
      "GET /proxies": { status: 200, body: [] },
      "PUT /download-clients/4": { status: 200, body: CLIENT },
    });
    renderPage(<DownloadClientsCard />);
    expect(await screen.findByText("Failed: auth_failed")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = screen.getByRole("dialog");
    expect((within(dialog).getByLabelText("Kind") as HTMLSelectElement).disabled).toBe(true);
    type("Category (optional)", "movies");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/download-clients/4")).toHaveLength(1));
    expect(api.find("PUT", "/download-clients/4")[0]?.body).not.toHaveProperty("secret");

    fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    const again = await screen.findByRole("dialog");
    type("Address", "http://elsewhere.lan:8080");
    fireEvent.click(within(again).getByRole("button", { name: "Save" }));
    expect(await within(again).findByText(/Enter the API key/)).toBeTruthy();
    expect(api.find("PUT", "/download-clients/4")).toHaveLength(1);
  });

  it("tests a client and shows the fixed words, not the client's own", async () => {
    mockApi({
      "GET /download-clients": { status: 200, body: [CLIENT] },
      "POST /download-clients/4/test": {
        status: 200,
        body: {
          ok: false,
          code: "auth_failed",
          message: "The download client refused the key or login.",
        },
      },
    });
    renderPage(<DownloadClientsCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    expect(await screen.findByText(/refused the key or login/)).toBeTruthy();
  });
});
