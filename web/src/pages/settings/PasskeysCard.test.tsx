import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { PasskeysCard, suggestedName } from "./PasskeysCard";

const KEY = {
  id: 3,
  name: "Laptop",
  rp_id: "localhost",
  algorithm: "ES256",
  backed_up: true,
  created_at: 1_794_000_000,
  last_used_at: null,
};
const OPTIONS = {
  challenge: "AQID",
  rp: { id: "localhost", name: "predatarr" },
  user: { id: "AAAAAAAAAAE", name: "admin" },
  algorithms: [-7, -8, -257],
  timeout_ms: 300_000,
  exclude: [],
};
const TWO_FACTOR_OFF = {
  status: 200,
  body: { enabled: false, enabled_at: null, recovery_codes_left: 0 },
};

/** A browser with WebAuthn whose device makes a credential (or refuses with `fail`). */
function withDevice(fail?: string) {
  vi.stubGlobal("PublicKeyCredential", function PublicKeyCredential() {});
  vi.stubGlobal("isSecureContext", true);
  const create = vi.fn(async () => {
    if (fail) throw Object.assign(new Error("x"), { name: fail });
    return {
      rawId: new Uint8Array([9]).buffer,
      response: {
        clientDataJSON: new Uint8Array([1, 2]).buffer,
        attestationObject: new Uint8Array([3, 4, 5]).buffer,
      },
    };
  });
  vi.stubGlobal("navigator", {
    ...navigator,
    userAgent: navigator.userAgent,
    credentials: { create },
  });
  return create;
}

afterEach(() => vi.unstubAllGlobals());

describe("passkeys card", () => {
  it("suggests a name from the kind of device", () => {
    expect(suggestedName("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)")).toBe("iPhone");
    expect(suggestedName("Mozilla/5.0 (Linux; Android 14; Pixel 8)")).toBe("Android phone");
    expect(suggestedName("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe("Windows PC");
    expect(suggestedName("Mozilla/5.0 (X11; Linux x86_64)")).toBe("Linux PC");
    expect(suggestedName("something else")).toBe("This device");
  });

  it("adds a passkey: the password, the device's answer and the name go to the server", async () => {
    const create = withDevice();
    let list = [] as (typeof KEY)[];
    const api = mockApi({
      "GET /auth/passkeys": () => ({ status: 200, body: list }),
      "GET /auth/2fa": TWO_FACTOR_OFF,
      "POST /auth/passkeys/register/options": { status: 200, body: OPTIONS },
      "POST /auth/passkeys/register": () => {
        list = [KEY];
        return { status: 201, body: KEY };
      },
    });
    renderPage(<PasskeysCard />, { path: "/settings/account" });
    fireEvent.click(await screen.findByRole("button", { name: "Add a passkey" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByLabelText("Code")).toBeNull();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: " Laptop " } });
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "hunter2" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));

    await waitFor(() => expect(api.find("POST", "/auth/passkeys/register")).toHaveLength(1));
    expect(api.find("POST", "/auth/passkeys/register/options")[0]?.body).toEqual({
      password: "hunter2",
    });
    expect(create).toHaveBeenCalledTimes(1);
    expect(api.find("POST", "/auth/passkeys/register")[0]?.body).toEqual({
      name: "Laptop",
      client_data_json: "AQI",
      attestation_object: "AwQF",
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const table = await screen.findByRole("table", { name: "Your passkeys" });
    expect(within(table).getByRole("rowheader").textContent).toContain("Laptop");
    expect(within(table).getByText("Synced")).toBeTruthy();
  });

  it("asks for a code with two-factor sign-in on, and says so when the prompt is closed", async () => {
    withDevice("NotAllowedError");
    const api = mockApi({
      "GET /auth/passkeys": { status: 200, body: [] },
      "GET /auth/2fa": {
        status: 200,
        body: { enabled: true, enabled_at: 1, recovery_codes_left: 9 },
      },
      "POST /auth/passkeys/register/options": { status: 200, body: OPTIONS },
    });
    renderPage(<PasskeysCard />, { path: "/settings/account" });
    fireEvent.click(await screen.findByRole("button", { name: "Add a passkey" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Password"), { target: { value: "hunter2" } });
    fireEvent.change(within(dialog).getByLabelText("Code"), { target: { value: "123456" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
    expect(await within(dialog).findByText(/closed or ran out/)).toBeTruthy();
    expect(api.find("POST", "/auth/passkeys/register/options")[0]?.body).toEqual({
      password: "hunter2",
      code: "123456",
    });
    expect(api.find("POST", "/auth/passkeys/register")).toHaveLength(0);
    // Both are good once: typed again for the next try.
    expect((within(dialog).getByLabelText("Password") as HTMLInputElement).value).toBe("");
    expect((within(dialog).getByLabelText("Code") as HTMLInputElement).value).toBe("");
  });

  it("renames and removes a passkey", async () => {
    withDevice();
    let list = [{ ...KEY, backed_up: false, rp_id: "predatarr.lan" }];
    const api = mockApi({
      "GET /auth/passkeys": () => ({ status: 200, body: list }),
      "GET /auth/2fa": TWO_FACTOR_OFF,
      "PATCH /auth/passkeys/{id}": (call) => {
        const { name } = call.body as { name: string };
        list = list.map((k) => ({ ...k, name }));
        return { status: 204 };
      },
      "DELETE /auth/passkeys/{id}": () => {
        list = [];
        return { status: 204 };
      },
    });
    renderPage(<PasskeysCard />, { path: "/settings/account" });
    // Made under another name of the server: said, so nobody wonders why it is not offered here.
    expect(await screen.findByText("Works at predatarr.lan")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Rename Laptop" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Desk" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(api.find("PATCH", "/auth/passkeys/3")[0]?.body).toEqual({ name: "Desk" }),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Remove Desk" }));
    const confirm = await screen.findByRole("alertdialog").catch(() => screen.findByRole("dialog"));
    fireEvent.click(within(confirm).getByRole("button", { name: "Remove passkey" }));
    await waitFor(() => expect(api.find("DELETE", "/auth/passkeys/3")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole("table")).toBeNull());
  });

  it("explains instead of offering the button where passkeys cannot work", async () => {
    // jsdom has no WebAuthn: the same as a browser without it.
    mockApi({
      "GET /auth/passkeys": { status: 200, body: [KEY] },
      "GET /auth/2fa": TWO_FACTOR_OFF,
    });
    renderPage(<PasskeysCard />, { path: "/settings/account" });
    expect(await screen.findByText("This browser has no passkeys.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Add a passkey" })).toBeNull();
    // What exists can still be removed.
    expect(screen.getByRole("button", { name: "Remove Laptop" })).toBeTruthy();
  });
});
