import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { NotificationsCard } from "./NotificationsCard";

const CHANNEL = {
  id: 4,
  name: "Phone",
  kind: "ntfy",
  summary: "ntfy.sh",
  events: ["backup_failed", "usenet_paused"],
  enabled: true,
  allow_http: false,
  proxy_id: null,
  last_sent_at: null,
  last_error: "timeout",
  last_error_at: 100,
  created_at: 1,
  updated_at: 1,
};

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("Notifications card", () => {
  it("adds an ntfy channel with the events chosen", async () => {
    let saved: unknown[] = [];
    const api = mockApi({
      "GET /notifications": () => ({ status: 200, body: saved }),
      "GET /proxies": { status: 200, body: [] },
      "POST /notifications": () => {
        saved = [CHANNEL];
        return { status: 201, body: CHANNEL };
      },
    });
    renderPage(<NotificationsCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add channel/ }));
    const dialog = screen.getByRole("dialog");
    type("Name", "Phone");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add channel" }));
    expect(await within(dialog).findByText(/Enter the full address/)).toBeTruthy();
    expect(api.find("POST", "/notifications")).toEqual([]);
    type("Topic address", "http://ntfy.lan/topic");
    expect(await within(dialog).findByText(/allow plain http/)).toBeTruthy();
    type("Topic address", "https://ntfy.sh/a-long-topic");
    type("Access token (optional)", "tk");
    fireEvent.click(within(dialog).getByRole("checkbox", { name: /Discovery found titles/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Add channel" }));
    await waitFor(() => expect(api.find("POST", "/notifications")).toHaveLength(1));
    expect(api.find("POST", "/notifications")[0]?.body).toEqual({
      name: "Phone",
      events: ["usenet_paused", "backup_failed", "login_locked", "discovery_proposed"],
      enabled: true,
      allow_http: false,
      proxy_id: null,
      config: { kind: "ntfy", url: "https://ntfy.sh/a-long-topic", token: "tk" },
    });
    expect(await screen.findByRole("table", { name: "Notification channels" })).toBeTruthy();
  });

  it("keeps the stored settings on an edit that types none, and shows the last failure", async () => {
    const api = mockApi({
      "GET /notifications": { status: 200, body: [CHANNEL] },
      "GET /proxies": { status: 200, body: [] },
      "PUT /notifications/4": { status: 200, body: CHANNEL },
    });
    renderPage(<NotificationsCard />);
    expect(await screen.findByText("Failed: timeout")).toBeTruthy();
    expect(screen.getByText("2 of 10")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText(/never shown again/)).toBeTruthy();
    expect((within(dialog).getByLabelText("Kind") as HTMLSelectElement).disabled).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/notifications/4")).toHaveLength(1));
    expect(api.find("PUT", "/notifications/4")[0]?.body).not.toHaveProperty("config");
  });

  it("asks the server to send a test and shows what happened", async () => {
    mockApi({
      "GET /notifications": { status: 200, body: [CHANNEL] },
      "POST /notifications/4/test": {
        status: 200,
        body: { ok: false, code: "tls", message: "The TLS connection failed." },
      },
    });
    renderPage(<NotificationsCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    expect(await screen.findByText("The TLS connection failed.")).toBeTruthy();
  });

  it("checks a mail channel's addresses before sending it", async () => {
    const api = mockApi({
      "GET /notifications": { status: 200, body: [] },
      "GET /proxies": { status: 200, body: [] },
    });
    renderPage(<NotificationsCard />);
    fireEvent.click(await screen.findByRole("button", { name: /Add channel/ }));
    const dialog = screen.getByRole("dialog");
    type("Name", "Mail");
    type("Kind", "email");
    type("Mail server", "smtp.example.org");
    type("From", "predatarr@example.org");
    type("To", "me@example.org, not an address");
    type("Login (optional)", "me");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add channel" }));
    expect(await within(dialog).findByText("Give 1–10 addresses, one per line.")).toBeTruthy();
    expect(within(dialog).getByText("Give the login and its password, or neither.")).toBeTruthy();
    expect(api.find("POST", "/notifications")).toEqual([]);
  });
});
