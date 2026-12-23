import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { guarding } from "../../lib/hooks";
import { answerDiscard } from "../../test/discard";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { TwoFactorCard } from "./TwoFactorCard";
import { UsersCard } from "./UsersCard";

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
    renderPage(
      <>
        <TwoFactorCard />
        <UsersCard />
      </>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "Turn on" }));

    type("Password", "correct horse battery");
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("img", { name: /QR code/ })).toBeTruthy();
    // The password's field is gone, and the code is what comes next.
    expect(document.activeElement).toBe(screen.getByLabelText("Code from the app"));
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
    // The Users table's Two-factor column follows.
    await waitFor(() => expect(api.find("GET", "/users")).toHaveLength(2));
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

  it("catches up when it was turned off elsewhere meanwhile", async () => {
    let enabled = true;
    const api = mockApi({
      "GET /auth/2fa": () => ({ status: 200, body: enabled ? ON : OFF }),
      "POST /auth/2fa/disable": () => {
        // An admin turned it off from the users list before this request arrived.
        enabled = false;
        return { status: 409, body: apiError("two_factor_off", "Two-factor sign-in is off.") };
      },
    });
    renderPage(<TwoFactorCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    type("Password", "correct horse battery");
    type("Code", "123456");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Turn off" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Two-factor sign-in is off.");
    // The card asks again, so it offers what fits the real state once the dialog is closed.
    await waitFor(() => expect(api.find("GET", "/auth/2fa")).toHaveLength(2));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("button", { name: "Turn on" })).toBeTruthy();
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

  it("has no Cancel to press while a change runs, as it could not stop it", async () => {
    let answer: (reply: { status: number }) => void = () => {};
    mockApi({
      "GET /auth/2fa": { status: 200, body: ON },
      "POST /auth/2fa/disable": () => new Promise((resolve) => (answer = resolve)),
    });
    renderPage(<TwoFactorCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    const dialog = screen.getByRole("dialog");
    type("Password", "correct horse battery");
    type("Code", "123456");
    fireEvent.click(within(dialog).getByRole("button", { name: "Turn off" }));
    const cancel = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" });
    await waitFor(() => expect(cancel.disabled).toBe(true));
    answer({ status: 204 });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("has no Cancel to press while the setup asks the server", async () => {
    let answer: (reply: { status: number; body: typeof SETUP }) => void = () => {};
    mockApi({
      "GET /auth/2fa": { status: 200, body: OFF },
      "POST /auth/2fa/setup": () => new Promise((resolve) => (answer = resolve)),
    });
    renderPage(<TwoFactorCard />);
    fireEvent.click(await screen.findByRole("button", { name: "Turn on" }));
    const dialog = screen.getByRole("dialog");
    type("Password", "correct horse battery");
    fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
    const cancel = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" });
    await waitFor(() => expect(cancel.disabled).toBe(true));
    answer({ status: 200, body: SETUP });
    await waitFor(() => expect(cancel.disabled).toBe(false));
  });

  describe("recovery codes on screen", () => {
    afterEach(() => void vi.restoreAllMocks());

    async function showCodes() {
      mockApi({
        "GET /auth/2fa": { status: 200, body: ON },
        "POST /auth/2fa/recovery-codes": { status: 200, body: { recovery_codes: CODES } },
      });
      renderPage(<TwoFactorCard />);
      fireEvent.click(await screen.findByRole("button", { name: "New recovery codes" }));
      type("Password", "correct horse battery");
      type("Code", "123456");
      fireEvent.click(screen.getByRole("button", { name: "Make new codes" }));
      await screen.findByRole("list", { name: "Recovery codes" });
      return screen.getByRole("dialog", { name: "Save your recovery codes" });
    }
    const gone = () =>
      waitFor(() => expect(screen.queryByRole("list", { name: "Recovery codes" })).toBeNull());

    it("asks before Escape or the close button throws them away", async () => {
      const dialog = await showCodes();
      fireEvent(dialog, new Event("cancel", { cancelable: true }));
      expect(answerDiscard("Keep editing")).toContain("not shown again");
      await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
      expect(screen.getByRole("list", { name: "Recovery codes" })).toBeTruthy();

      fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
      answerDiscard("Close");
      await gone();
    });

    it("asks before a jump to another page drops them", async () => {
      const dialog = await showCodes();
      expect(guarding()).toBe(true);

      // Once they are saved nothing stands in the way.
      fireEvent.click(within(dialog).getByRole("button", { name: "I saved them" }));
      await gone();
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(guarding()).toBe(false);
    });

    it("closes without a question once they reached the clipboard", async () => {
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { writeText: () => Promise.resolve() },
      });
      onTestFinished(() => void Reflect.deleteProperty(navigator, "clipboard"));
      const dialog = await showCodes();
      fireEvent.click(within(dialog).getByRole("button", { name: "Copy" }));
      await screen.findByText("Copied to the clipboard.");
      expect(guarding()).toBe(false);
      fireEvent(dialog, new Event("cancel", { cancelable: true }));
      await gone();
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
  });
});
