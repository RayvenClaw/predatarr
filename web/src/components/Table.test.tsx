import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Table } from "./ui";

function Sample({ extra = false, blank = false }: { extra?: boolean; blank?: boolean }) {
  return (
    <Table aria-label="Sessions">
      <thead>
        <tr>
          <th scope="col">User</th>
          <th scope="col">Last seen</th>
          <th scope="col">
            <span className="visually-hidden">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        <tr>
          <th scope="row">admin</th>
          <td>today</td>
          <td>
            <button type="button">Revoke</button>
          </td>
        </tr>
        {extra && (
          <tr>
            <td>guest</td>
            <td>{blank ? <span /> : "never"}</td>
            <td />
          </tr>
        )}
      </tbody>
    </Table>
  );
}

describe("Table", () => {
  it("names each cell after its column, for a phone's cards", () => {
    render(<Sample />);
    expect(screen.getByText("today").getAttribute("data-label")).toBe("Last seen");
  });

  it("does not label the row's title, or a column whose header is hidden", () => {
    render(<Sample />);
    expect(screen.getByRole("rowheader", { name: "admin" }).hasAttribute("data-label")).toBe(false);
    expect(
      screen.getByRole("button", { name: "Revoke" }).closest("td")?.hasAttribute("data-label"),
    ).toBe(false);
  });

  it("keeps table roles, which the block layout on a phone would drop", () => {
    render(<Sample />);
    const table = screen.getByRole("table", { name: "Sessions" });
    expect(table.getAttribute("role")).toBe("table");
    expect(screen.getByText("today").getAttribute("role")).toBe("cell");
    expect(screen.getByText("Last seen").getAttribute("role")).toBe("columnheader");
  });

  it("labels a card's line with a shortened header's whole name", () => {
    render(
      <Table aria-label="Providers">
        <thead>
          <tr>
            <th scope="col" data-long="Connections opened">
              Opened
            </th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <td>9</td>
          </tr>
        </tbody>
      </Table>,
    );
    expect(screen.getByText("9").getAttribute("data-label")).toBe("Connections opened");
  });

  it("labels a row that arrives later", async () => {
    const { rerender } = render(<Sample />);
    rerender(<Sample extra />);
    await waitFor(() => expect(screen.getByText("guest").getAttribute("data-label")).toBe("User"));
  });

  it("marks a labelled cell with nothing in it, which a phone's card leaves out", async () => {
    const { rerender } = render(<Sample />);
    expect(screen.getByText("today").hasAttribute("data-empty")).toBe(false);
    rerender(<Sample extra />);
    await waitFor(() => expect(screen.getByText("guest").getAttribute("data-label")).toBe("User"));
    const blank = screen.getByText("never").closest("tr")?.cells[1];
    expect(blank?.hasAttribute("data-empty")).toBe(false);
    rerender(<Sample extra blank />);
    await waitFor(() => expect(blank?.hasAttribute("data-empty")).toBe(true));
    // A cell that holds only a control is not empty, and one without a label has no card line.
    expect(
      screen.getByRole("button", { name: "Revoke" }).closest("td")?.hasAttribute("data-empty"),
    ).toBe(false);
  });
});
