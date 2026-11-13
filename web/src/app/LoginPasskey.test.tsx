import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../test/mockApi";
import { renderPage } from "../test/render";
import { Login } from "./Login";

const OPTIONS = { challenge: "AQID", rp_id: "localhost", timeout_ms: 300_000 };

function withDevice(fail?: string) {
  vi.stubGlobal("PublicKeyCredential", function PublicKeyCredential() {});
  vi.stubGlobal("isSecureContext", true);
  const get = vi.fn(async () => {
    if (fail) throw Object.assign(new Error("x"), { name: fail });
    return {
      rawId: new Uint8Array([7]).buffer,
      response: {
        clientDataJSON: new Uint8Array([1]).buffer,
        authenticatorData: new Uint8Array([2]).buffer,
        signature: new Uint8Array([3]).buffer,
        userHandle: null,
      },
    };
  });
  vi.stubGlobal("navigator", { ...navigator, credentials: { get } });
  return get;
}

afterEach(() => vi.unstubAllGlobals());

describe("signing in with a passkey", () => {
  it("is not offered where the browser has none", () => {
    mockApi({});
    renderPage(<Login />, { path: "/" });
    expect(screen.getByRole("button", { name: "Sign in" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Sign in with a passkey" })).toBeNull();
  });

  it("asks the server for a challenge, the device for a signature, and sends it", async () => {
    const get = withDevice();
    const api = mockApi({
      "POST /auth/passkeys/login/options": { status: 200, body: OPTIONS },
      "POST /auth/passkeys/login": { status: 200, body: { kind: "user", name: "admin" } },
    });
    renderPage(<Login />, { path: "/" });
    fireEvent.click(screen.getByRole("button", { name: "Sign in with a passkey" }));
    await waitFor(() => expect(api.find("POST", "/auth/passkeys/login")).toHaveLength(1));
    expect(get).toHaveBeenCalledTimes(1);
    const options = api.find("POST", "/auth/passkeys/login/options")[0];
    // Bodiless, and still JSON for the CSRF guard.
    expect(options?.headers.get("content-type")).toBe("application/json");
    expect(api.find("POST", "/auth/passkeys/login")[0]?.body).toEqual({
      credential_id: "Bw",
      client_data_json: "AQ",
      authenticator_data: "Ag",
      signature: "Aw",
    });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says what went wrong and leaves the password form usable", async () => {
    withDevice();
    mockApi({
      "POST /auth/passkeys/login/options": { status: 200, body: OPTIONS },
      "POST /auth/passkeys/login": {
        status: 401,
        body: apiError("invalid_passkey", "That passkey could not be used to sign in."),
      },
    });
    renderPage(<Login />, { path: "/" });
    fireEvent.click(screen.getByRole("button", { name: "Sign in with a passkey" }));
    expect(await screen.findByText("That passkey could not be used to sign in.")).toBeTruthy();
    await waitFor(() =>
      expect(screen.getByRole<HTMLButtonElement>("button", { name: "Sign in" }).disabled).toBe(
        false,
      ),
    );
  });

  it("words a closed prompt without asking the server to sign in", async () => {
    withDevice("NotAllowedError");
    const api = mockApi({ "POST /auth/passkeys/login/options": { status: 200, body: OPTIONS } });
    renderPage(<Login />, { path: "/" });
    fireEvent.click(screen.getByRole("button", { name: "Sign in with a passkey" }));
    expect(await screen.findByText(/closed or ran out/)).toBeTruthy();
    expect(api.find("POST", "/auth/passkeys/login")).toHaveLength(0);
  });
});
