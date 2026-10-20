import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { Button, Confirm } from "./ui";

function Rows() {
  const [rows, setRows] = useState([1, 2]);
  return (
    <main id="main" tabIndex={-1}>
      <ul>
        {rows.map((r) => (
          <li key={r}>
            <Confirm
              trigger={<Button>Remove {r}</Button>}
              title={`Remove ${r}?`}
              description="It goes away."
              confirmLabel="Remove it"
              onConfirm={async () => setRows((rs) => rs.filter((x) => x !== r))}
            />
          </li>
        ))}
      </ul>
    </main>
  );
}

describe("confirm dialog", () => {
  it("keeps focus in the page when what it removed was its own trigger", async () => {
    render(<Rows />);
    fireEvent.click(screen.getByRole("button", { name: "Remove 1" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove 1?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove it" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Remove 1" })).toBeNull());
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
  });

  it("returns focus to its trigger when that is still there", async () => {
    render(<Rows />);
    fireEvent.click(screen.getByRole("button", { name: "Remove 2" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Remove 2?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove 2" })),
    );
  });
});
