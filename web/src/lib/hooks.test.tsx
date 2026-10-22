import { fireEvent, render, screen } from "@testing-library/react";
import { Link, MemoryRouter, Route, Routes } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { confirmLeave, useLeaveGuard } from "./hooks";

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

function renderForm(dirty: boolean) {
  return render(
    <MemoryRouter initialEntries={["/form"]}>
      <Routes>
        <Route path="/form" element={<Form dirty={dirty} />} />
        <Route path="/elsewhere" element={<p>Arrived</p>} />
      </Routes>
    </MemoryRouter>,
  );
}

describe("leave guard", () => {
  afterEach(() => vi.restoreAllMocks());

  it("asks before a link leaves a form with unsaved changes, and stays on No", () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    renderForm(true);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(confirm).toHaveBeenCalledOnce();
    expect(screen.queryByText("Arrived")).toBeNull();
    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(screen.getByText("Arrived")).toBeTruthy();
  });

  it("asks once when several dirty forms share the page", () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    render(
      <MemoryRouter initialEntries={["/form"]}>
        <Routes>
          <Route
            path="/form"
            element={
              <>
                <OtherForm />
                <Form dirty />
              </>
            }
          />
          <Route path="/elsewhere" element={<p>Arrived</p>} />
        </Routes>
      </MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(confirm).toHaveBeenCalledOnce();
    expect(screen.queryByText("Arrived")).toBeNull();
    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(screen.getByText("Arrived")).toBeTruthy();
  });

  it("lets links within the page and clean forms through without asking", () => {
    const confirm = vi.spyOn(window, "confirm");
    renderForm(true);
    fireEvent.click(screen.getByRole("link", { name: "Same page" }));
    expect(confirm).not.toHaveBeenCalled();
  });

  it("lets the skip link through without asking", () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    const skip = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <MemoryRouter initialEntries={["/form"]}>
        {/* The shell's, which <base href> resolves to the app's root. */}
        <a href="#main" onClick={skip}>
          Skip to content
        </a>
        <Routes>
          <Route path="/form" element={<Form dirty />} />
        </Routes>
      </MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("link", { name: "Skip to content" }));
    expect(confirm).not.toHaveBeenCalled();
    expect(skip).toHaveBeenCalledOnce();
  });

  it("does not ask while nothing is unsaved", () => {
    const confirm = vi.spyOn(window, "confirm");
    renderForm(false);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(confirm).not.toHaveBeenCalled();
    expect(screen.getByText("Arrived")).toBeTruthy();
  });

  it("lets other navigation ask the same question while a form is dirty", () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    const view = renderForm(false);
    expect(confirmLeave()).toBe(true);
    expect(confirm).not.toHaveBeenCalled();
    view.unmount();
    renderForm(true).unmount();
    expect(confirmLeave()).toBe(true);
    renderForm(true);
    expect(confirmLeave()).toBe(false);
    expect(confirm).toHaveBeenCalledOnce();
  });

  it("has the browser ask before closing or reloading the tab", () => {
    renderForm(true);
    const unload = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(unload);
    expect(unload.defaultPrevented).toBe(true);
  });
});
