import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { TwoFactorCard } from "./TwoFactorCard";

const OFF = { enabled: false, enabled_at: null, recovery_codes_left: 0 };
const ON = { enabled: true, enabled_at: 1_700_000_000, recovery_codes_left: 10 };
const SETUP = { secret: "GEZDGNBV", uri: "otpauth://totp/x", qr: ["101", "010", "101"] };
const CODES = ["AAAAA-BBBBB", "CCCCC-DDDDD"];

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("Two-factor sign-in card", () => {
  it("walks through password, app code and recovery codes", async () => {
    let enabled = false;
    const api = mockApi({
      "GET /auth/2fa": () => ({ status: 200, body: enabled ? ON : OFF }),
      "POST /auth/2fa/setup": { status: 200, body: SETUP },
      "POST /auth/2fa/enable": () => {
        enabled = true;
        return { status: 200, body: { recovery_codes: CODES } };
      },
    });
    renderPage(<TwoFactorCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Turn on" }));

    type("Password", "correct horse battery");
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("img", { name: /QR code/ })).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("Or type this key into the app").value).toBe(
      SETUP.secret,
    );
    expect(api.find("POST", "/auth/2fa/setup")[0]?.body).toEqual({
      password: "correct horse battery",
    });

    type("Code from the app", "123456");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Turn on" }));
    const list = await screen.findByRole("list", { name: "Recovery codes" });
    expect(within(list).getByText("AAAAA-BBBBB")).toBeTruthy();
    expect(api.find("POST", "/auth/2fa/enable")[0]?.body).toEqual({ code: "123456" });

    fireEvent.click(screen.getByRole("button", { name: "I saved them" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "Recovery codes" })).toBeNull());
    expect(await screen.findByText(/10 recovery codes left/)).toBeTruthy();
  });

  it("says a wrong code and lets the user try again", async () => {
    mockApi({
      "GET /auth/2fa": { status: 200, body: OFF },
      "POST /auth/2fa/setup": { status: 200, body: SETUP },
      "POST /auth/2fa/enable": {
        status: 403,
        body: apiError("invalid_code", "That code is not right."),
      },
    });
    renderPage(<TwoFactorCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Turn on" }));
    type("Password", "correct horse battery");
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await screen.findByRole("img", { name: /QR code/ });
    type("Code from the app", "000000");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Turn on" }));
    expect((await screen.findByRole("alert")).textContent).toContain("That code is not right.");
    expect(screen.getByLabelText<HTMLInputElement>("Code from the app").value).toBe("");
  });

  it("takes the password and a code to turn it off", async () => {
    let enabled = true;
    const api = mockApi({
      "GET /auth/2fa": () => ({ status: 200, body: enabled ? ON : OFF }),
      "POST /auth/2fa/disable": () => {
        enabled = false;
        return { status: 204 };
      },
    });
    renderPage(<TwoFactorCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    type("Password", "correct horse battery");
    type("Code", "123456");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Turn off" }));
    expect(await screen.findByRole("button", { name: "Turn on" })).toBeTruthy();
    expect(api.find("POST", "/auth/2fa/disable")[0]?.body).toEqual({
      password: "correct horse battery",
      code: "123456",
    });
  });

  it("shows new recovery codes once and warns when few are left", async () => {
    mockApi({
      "GET /auth/2fa": { status: 200, body: { ...ON, recovery_codes_left: 1 } },
      "POST /auth/2fa/recovery-codes": { status: 200, body: { recovery_codes: CODES } },
    });
    renderPage(<TwoFactorCard />);
    expect(await screen.findByText(/1 recovery code left/)).toBeTruthy();
    expect(screen.getByText(/Few recovery codes are left/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "New recovery codes" }));
    type("Password", "correct horse battery");
    type("Code", "AAAAA-BBBBB");
    fireEvent.click(screen.getByRole("button", { name: "Make new codes" }));
    expect(await screen.findByRole("list", { name: "Recovery codes" })).toBeTruthy();
  });
});
