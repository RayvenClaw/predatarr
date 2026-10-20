import { fireEvent, render, screen } from "@testing-library/react";
import { Link, MemoryRouter, Route, Routes } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useLeaveGuard } from "./hooks";

function Form({ dirty }: { dirty: boolean }) {
  useLeaveGuard(dirty);
  return (
    <>
      <Link to="/elsewhere">Elsewhere</Link>
      <Link to="/form?tab=2">Same page</Link>
    </>
  );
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

  it("lets links within the page and clean forms through without asking", () => {
    const confirm = vi.spyOn(window, "confirm");
    renderForm(true);
    fireEvent.click(screen.getByRole("link", { name: "Same page" }));
    expect(confirm).not.toHaveBeenCalled();
  });

  it("does not ask while nothing is unsaved", () => {
    const confirm = vi.spyOn(window, "confirm");
    renderForm(false);
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    expect(confirm).not.toHaveBeenCalled();
    expect(screen.getByText("Arrived")).toBeTruthy();
  });

  it("has the browser ask before closing or reloading the tab", () => {
    renderForm(true);
    const unload = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(unload);
    expect(unload.defaultPrevented).toBe(true);
  });
});
