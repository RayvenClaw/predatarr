import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { BrowserRouter, Link, MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { LeavePrompt, Modal } from "../components/ui";
import { guarding, installBackGuard, leaveThen, useLeaveGuard } from "./hooks";

function Form({ dirty }: { dirty: boolean }) {
  useLeaveGuard(dirty);
  return (
    <>
      <Link to="/elsewhere">Elsewhere</Link>
      <Link to="/form?tab=2">Same page</Link>
    </>
  );
}

/** A second form on the same page, such as another kept-mounted tab. */
function OtherForm() {
  useLeaveGuard(true);
  return null;
}

function Where() {
  const loc = useLocation();
  return <output aria-label="Where">{loc.pathname + loc.search}</output>;
}

function renderAt(form: ReactNode) {
  return render(
    <MemoryRouter initialEntries={["/form"]}>
      <LeavePrompt />
      <Where />
      <Routes>
        <Route path="/form" element={form} />
        <Route path="/elsewhere" element={<p>Arrived</p>} />
      </Routes>
    </MemoryRouter>,
  );
}

const prompt = () => screen.queryByRole("alertdialog", { name: /Leave without saving/ });
const where = () => screen.getByRole("status", { name: "Where" }).textContent;

describe("leave guard", () => {
  it("asks in the app before a link leaves a form with unsaved changes, and stays on Stay", async () => {
    renderAt(<Form dirty />);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    const ask = await screen.findByRole("alertdialog", { name: /Leave without saving/ });
    fireEvent.click(within(ask).getByRole("button", { name: "Stay" }));
    expect(prompt()).toBeNull();
    expect(screen.queryByText("Arrived")).toBeNull();

    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    fireEvent.click(await screen.findByRole("button", { name: "Leave" }));
    expect(await screen.findByText("Arrived")).toBeTruthy();
  });

  it("asks once when several dirty forms share the page", async () => {
    renderAt(
      <>
        <OtherForm />
        <Form dirty />
      </>,
    );
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    await screen.findByRole("alertdialog", { name: /Leave without saving/ });
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
  });

  it("lets links within the page and clean forms through without asking", async () => {
    renderAt(<Form dirty />);
    fireEvent.click(screen.getByRole("link", { name: "Same page" }));
    expect(prompt()).toBeNull();
    expect(where()).toBe("/form?tab=2");
  });

  it("does not ask while nothing is unsaved", async () => {
    renderAt(<Form dirty={false} />);
    expect(guarding()).toBe(false);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(await screen.findByText("Arrived")).toBeTruthy();
    expect(prompt()).toBeNull();
  });

  it("lets the skip link through without asking", () => {
    renderAt(
      <>
        {/* The shell's, which <base href> resolves to the app's root. */}
        <a href="#main">Skip to content</a>
        <Form dirty />
      </>,
    );
    const click = new MouseEvent("click", { bubbles: true, cancelable: true });
    screen.getByRole("link", { name: "Skip to content" }).dispatchEvent(click);
    expect(prompt()).toBeNull();
  });

  it("asks before a navigation the code starts, and runs it on Leave", async () => {
    renderAt(<Form dirty />);
    let went = false;
    act(() => leaveThen(() => (went = true)));
    expect(went).toBe(false);
    fireEvent.click(await screen.findByRole("button", { name: "Leave" }));
    expect(went).toBe(true);
  });

  it("has the browser ask before closing or reloading the tab", () => {
    renderAt(<Form dirty />);
    const unload = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(unload);
    expect(unload.defaultPrevented).toBe(true);
  });
});

describe("Back with unsaved changes", () => {
  afterEach(() => window.history.replaceState(null, "", "/"));

  function Start() {
    return <Link to="/form">To the form</Link>;
  }

  it("is held before the router acts, and taken on Leave", async () => {
    // As main.tsx does, before the router: a window runs its popstate listeners in the order
    // they were added (Chromium does so whatever the capture flag; jsdom would not show that).
    installBackGuard();
    window.history.replaceState(null, "", "/start");
    render(
      <BrowserRouter>
        <LeavePrompt />
        <Where />
        <Routes>
          <Route path="/start" element={<Start />} />
          <Route path="/form" element={<Form dirty />} />
          <Route path="/elsewhere" element={<p>Arrived</p>} />
        </Routes>
      </BrowserRouter>,
    );
    fireEvent.click(screen.getByRole("link", { name: "To the form" }));
    await waitFor(() => expect(where()).toBe("/form"));

    act(() => window.history.back());
    const ask = await screen.findByRole("alertdialog", { name: /Leave without saving/ });
    // The browser was stepped back to the form's entry; the router never left it.
    await waitFor(() => expect(window.location.pathname).toBe("/form"));
    expect(where()).toBe("/form");

    fireEvent.click(within(ask).getByRole("button", { name: "Stay" }));
    await waitFor(() => expect(where()).toBe("/form"));
    // Leave at once, before the browser has undone the held Back: it still leaves, once.
    act(() => window.history.back());
    fireEvent.click(await screen.findByRole("button", { name: "Leave" }));
    await waitFor(() => expect(where()).toBe("/start"));
    expect(window.location.pathname).toBe("/start");
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(where()).toBe("/start");
  });
});

describe("a dialog with unsaved input on a phone's Back", () => {
  it("opens again and asks when the browser closes it regardless", async () => {
    let open = true;
    render(
      <Modal open onOpenChange={(o) => (open = o)} title="Add an instance" dirty>
        <input aria-label="API key" defaultValue="abc" />
      </Modal>,
    );
    const dialog = screen.getByRole("dialog", { name: "Add an instance" }) as HTMLDialogElement;
    // What Chrome does on Android's Back without a recent tap: a close request it does not let
    // the page refuse, then the close itself.
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    dialog.close();
    fireEvent(dialog, new Event("close"));
    expect(dialog.open).toBe(true);
    expect(open).toBe(true);
    expect(await screen.findByRole("alertdialog", { name: /Close without saving/ })).toBeTruthy();
    expect((screen.getByLabelText("API key") as HTMLInputElement).value).toBe("abc");
  });

  it("closes as before when nothing would be lost", () => {
    let open = true;
    render(
      <Modal open onOpenChange={(o) => (open = o)} title="Add an instance">
        <input aria-label="API key" />
      </Modal>,
    );
    const dialog = screen.getByRole("dialog", { name: "Add an instance" }) as HTMLDialogElement;
    dialog.close();
    fireEvent(dialog, new Event("close"));
    expect(open).toBe(false);
  });
});
