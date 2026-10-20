import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { Button, Confirm, Modal } from "./ui";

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

/** A browser focuses the button it clicks; the dialog puts focus back there on closing. */
function clickButton(name: string) {
  const button = screen.getByRole("button", { name });
  button.focus();
  fireEvent.click(button);
}

describe("confirm dialog", () => {
  it("keeps focus in the page when what it removed was its own trigger", async () => {
    render(<Rows />);
    clickButton("Remove 1");
    const dialog = await screen.findByRole("alertdialog", { name: "Remove 1?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove it" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Remove 1" })).toBeNull());
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
  });

  it("returns focus to its trigger when that is still there", async () => {
    render(<Rows />);
    clickButton("Remove 2");
    const dialog = await screen.findByRole("alertdialog", { name: "Remove 2?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove 2" })),
    );
  });
});

function Editor() {
  const [open, setOpen] = useState(true);
  return (
    <>
      <Button onClick={() => setOpen(true)}>Edit</Button>
      <Modal open={open} onOpenChange={setOpen} title="Edit it" description="Change the name.">
        <Confirm
          trigger={<Button>Delete</Button>}
          title="Delete it?"
          description="It goes away."
          confirmLabel="Delete it"
          onConfirm={async () => {}}
        />
      </Modal>
    </>
  );
}

/** What a browser fires on Escape (jsdom has no modal dialogs). */
const pressEscape = (dialog: HTMLElement) =>
  fireEvent(dialog, new Event("cancel", { cancelable: true }));

/** A press on the backdrop lands on the <dialog> itself, outside its box. */
const pressBackdrop = (dialog: HTMLElement) => {
  fireEvent.pointerDown(dialog, { clientX: 5, clientY: 5 });
  fireEvent.click(dialog, { clientX: 5, clientY: 5 });
};

describe("modal dialog", () => {
  it("is named and described by its title and description", () => {
    render(<Editor />);
    expect(screen.getByRole("dialog", { name: "Edit it", description: "Change the name." }));
  });

  it("closes on Escape, a backdrop click and its close button", () => {
    render(<Editor />);
    pressEscape(screen.getByRole("dialog"));
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    pressBackdrop(screen.getByRole("dialog"));
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("stays open for clicks inside it, even one that ends on the backdrop", () => {
    render(<Editor />);
    const dialog = screen.getByRole("dialog");
    const text = within(dialog).getByText("Change the name.");
    fireEvent.click(text);
    fireEvent.pointerDown(text, { clientX: 5, clientY: 5 });
    fireEvent.click(dialog, { clientX: 5, clientY: 5 });
    expect(screen.getByRole("dialog")).toBe(dialog);
  });

  it("closes only the innermost of nested dialogs, and a confirmation not from its backdrop", () => {
    render(<Editor />);
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    const confirm = screen.getByRole("alertdialog", { name: "Delete it?" });
    pressBackdrop(confirm);
    expect(screen.getByRole("alertdialog")).toBe(confirm);
    pressEscape(confirm);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("dialog", { name: "Edit it" })).toBeTruthy();
  });
});
