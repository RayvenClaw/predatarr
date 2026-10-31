import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../test/mockApi";
import { renderPage } from "../test/render";
import { InstanceSelect } from "./InstanceSelect";

describe("InstanceSelect", () => {
  it("offers every instance and reports the choice as a number or null", async () => {
    mockApi({ "GET /instances": { status: 200, body: [{ id: 7, name: "Radarr" }] } });
    const onChange = vi.fn();
    renderPage(<InstanceSelect aria-label="Instance" value={null} onChange={onChange} />);
    await screen.findByRole("option", { name: "Radarr" });
    const select = screen.getByRole("combobox", { name: "Instance" });
    fireEvent.change(select, { target: { value: "7" } });
    expect(onChange).toHaveBeenLastCalledWith(7);
  });

  it("says the list failed instead of reading All instances", async () => {
    mockApi({ "GET /instances": { status: 500, body: apiError("internal", "Nope.") } });
    renderPage(<InstanceSelect aria-label="Instance" value={null} onChange={() => {}} />);
    expect(
      await screen.findByRole("option", { name: "Could not load the instances" }),
    ).toBeTruthy();
    expect(screen.queryByRole("option", { name: "All instances" })).toBeNull();
  });
});
