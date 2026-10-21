import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { BrowserRouter, useSearchParams } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { formatDateTime, formatRelative } from "../lib/format";
import {
  Button,
  Confirm,
  Dialog,
  ErrorText,
  Loading,
  Modal,
  Progress,
  RelTime,
  Skeleton,
  Skeletons,
} from "./ui";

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

/** Opens a confirmation and starts its action, which runs until the test ends it. */
function startConfirm() {
  let resolve = () => {};
  let reject: (e: unknown) => void = () => {};
  render(
    <Confirm
      trigger={<Button>Delete</Button>}
      title="Delete it?"
      description="It goes away."
      confirmLabel="Delete it"
      onConfirm={() =>
        new Promise<void>((res, rej) => {
          resolve = res;
          reject = rej;
        })
      }
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  const dialog = screen.getByRole("alertdialog", { name: "Delete it?" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Delete it" }));
  return { dialog, resolve: () => resolve(), reject: (e: unknown) => reject(e) };
}

describe("confirmation colour", () => {
  const open = (variant?: "danger" | "primary") => {
    render(
      <Confirm
        trigger={<Button>Lift it</Button>}
        title="Lift it?"
        description="It can be searched again."
        confirmLabel="Lift block"
        confirmVariant={variant}
        onConfirm={async () => {}}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Lift it" }));
    return screen.getByRole("button", { name: "Lift block" }).className;
  };

  it("paints the action red by default", () => {
    expect(open()).toMatch(/danger/);
  });

  it("paints an action that destroys nothing as primary", () => {
    const classes = open("primary");
    expect(classes).toMatch(/primary/);
    expect(classes).not.toMatch(/danger/);
  });
});

describe("running confirmation", () => {
  it("cannot be cancelled while its action runs, and then shows the failure", async () => {
    const { dialog, reject } = startConfirm();
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" }).disabled).toBe(
      true,
    );
    pressEscape(dialog);
    expect(screen.getByRole("alertdialog")).toBe(dialog);
    reject(new ApiError(409, "conflict", "It is in use.", "req-9"));
    expect(await within(dialog).findByText("It is in use.")).toBeTruthy();
    expect(within(dialog).getByText("Request ID: req-9")).toBeTruthy();
    expect(within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" }).disabled).toBe(
      false,
    );
  });

  it("shows the failure even after the browser closed it regardless", async () => {
    const { dialog, reject } = startConfirm();
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    reject(new ApiError(409, "conflict", "It is in use."));
    const reopened = await screen.findByRole("alertdialog", { name: "Delete it?" });
    expect(within(reopened).getByText("It is in use.")).toBeTruthy();
  });

  it("closes once its action succeeds", async () => {
    const { resolve } = startConfirm();
    resolve();
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  });
});

function Editor({ dismissable, dirty }: { dismissable?: boolean; dirty?: boolean }) {
  const [open, setOpen] = useState(true);
  return (
    <>
      <Button onClick={() => setOpen(true)}>Edit</Button>
      <Modal
        open={open}
        onOpenChange={setOpen}
        title="Edit it"
        description="Change the name."
        dismissable={dismissable}
        dirty={dirty}
      >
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

  it("can ignore a click beside it, but still closes on Escape and its close button", () => {
    render(<Editor dismissable={false} />);
    pressBackdrop(screen.getByRole("dialog"));
    expect(screen.getByRole("dialog")).toBeTruthy();
    pressEscape(screen.getByRole("dialog"));
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("asks before Escape or its close button discard unsaved input, and ignores the backdrop", () => {
    const confirm = vi.fn(() => false);
    vi.stubGlobal("confirm", confirm);
    render(<Editor dirty />);
    const dialog = screen.getByRole("dialog");
    pressBackdrop(dialog);
    expect(confirm).not.toHaveBeenCalled();
    pressEscape(dialog);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("dialog")).toBe(dialog);

    confirm.mockReturnValue(true);
    pressEscape(dialog);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("follows the browser when it closes regardless", () => {
    const confirm = vi.fn(() => false);
    vi.stubGlobal("confirm", confirm);
    render(<Editor dirty />);
    fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: false }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(confirm).not.toHaveBeenCalled();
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

describe("progress bar", () => {
  it("fills to the share done once the total is known", () => {
    render(<Progress value={5} max={20} label="Sync" />);
    const bar = screen.getByRole("progressbar", { name: "Sync" });
    expect(bar.getAttribute("aria-valuenow")).toBe("5");
    expect((bar.firstElementChild as HTMLElement).style.width).toBe("25%");
  });

  it("claims no share before the total is known", () => {
    render(<Progress value={0} max={0} label="Sync" />);
    const bar = screen.getByRole("progressbar", { name: "Sync" });
    expect(bar.getAttribute("aria-valuenow")).toBeNull();
    const fill = bar.firstElementChild as HTMLElement;
    expect(fill.style.width).toBe("");
    expect(fill.className).toMatch(/progressIndeterminate/);
  });
});

describe("button", () => {
  it("stays focusable while busy, but ignores clicks and submits nothing", () => {
    const onClick = vi.fn();
    const onSubmit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    const form = (busy: boolean) => (
      <form onSubmit={onSubmit}>
        <Button type="submit" busy={busy} onClick={onClick}>
          Save
        </Button>
      </form>
    );
    const { rerender } = render(form(false));
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    button.focus();
    rerender(form(true));
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(button.getAttribute("aria-busy")).toBe("true");
    expect(document.activeElement).toBe(button);
    fireEvent.click(button);
    expect(onClick).not.toHaveBeenCalled();
    expect(onSubmit).not.toHaveBeenCalled();

    rerender(form(false));
    expect(button.hasAttribute("aria-disabled")).toBe(false);
    fireEvent.click(button);
    expect(onClick).toHaveBeenCalledTimes(1);
    expect(onSubmit).toHaveBeenCalledTimes(1);
  });

  it("is really disabled only when told so", () => {
    render(<Button disabled>Save</Button>);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Save" }).disabled).toBe(true);
  });

  it("keeps focus while busy even when also told to be disabled", () => {
    const onClick = vi.fn();
    // As call sites write it: disabled={x.isPending} beside busy={x.isPending}.
    const button = (busy: boolean, disabled: boolean) => (
      <Button busy={busy} disabled={disabled} onClick={onClick}>
        Check
      </Button>
    );
    const { rerender } = render(button(false, false));
    const el = screen.getByRole<HTMLButtonElement>("button", { name: "Check" });
    el.focus();
    rerender(button(true, true));
    expect(el.disabled).toBe(false);
    expect(el.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(el);
    fireEvent.click(el);
    expect(onClick).not.toHaveBeenCalled();

    // Done, but disabled for another reason (a decision already made): disabled for real.
    rerender(button(false, true));
    expect(el.disabled).toBe(true);
    expect(el.hasAttribute("aria-disabled")).toBe(false);
  });
});

function Drawer() {
  const [open, setOpen] = useState(false);
  return (
    <main id="main" tabIndex={-1}>
      <Button onClick={() => setOpen(true)}>Menu</Button>
      {open && (
        <Dialog onClose={() => setOpen(false)} aria-label="Navigation">
          <Button onClick={() => setOpen(false)}>Close menu</Button>
          <Button
            onClick={() => {
              window.history.pushState({}, "", "/elsewhere");
              setOpen(false);
            }}
          >
            Elsewhere
          </Button>
        </Dialog>
      )}
    </main>
  );
}

/** A dialog held in the URL, like the findings drawer's ?item= or an editor's ?edit=1. */
function Filters() {
  const [params, setParams] = useSearchParams();
  const set = (name: string, value: string | null) =>
    setParams((p) => {
      const next = new URLSearchParams(p);
      if (value === null) next.delete(name);
      else next.set(name, value);
      return next;
    });
  return (
    <main id="main" tabIndex={-1}>
      <Button onClick={() => set("filters", "1")}>More filters</Button>
      <Modal
        open={params.has("filters")}
        onOpenChange={(open) => set("filters", open ? "1" : null)}
        title="More filters"
      >
        <Button onClick={() => set("state", "open")}>Only open</Button>
      </Modal>
    </main>
  );
}

describe("dialog focus", () => {
  it("opens on the field marked data-autofocus rather than the close button", () => {
    render(
      <Modal open onOpenChange={() => {}} title="Add it">
        <input aria-label="Name" data-autofocus />
      </Modal>,
    );
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Name" }));
  });

  it("gives focus to the new page, not its opener, when it closed for a navigation", async () => {
    const start = window.location.pathname;
    render(<Drawer />);
    clickButton("Menu");
    // Focus moves into the dialog first, so only the refocus can bring it back.
    clickButton("Close menu");
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Menu" })),
    );

    clickButton("Menu");
    fireEvent.click(screen.getByRole("button", { name: "Elsewhere" }));
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
    window.history.replaceState({}, "", start);
  });

  it("returns to its opener when it lived in the query string, filters and all", async () => {
    const start = window.location.pathname;
    render(
      <BrowserRouter>
        <Filters />
      </BrowserRouter>,
    );
    clickButton("More filters");
    expect(window.location.search).toBe("?filters=1");
    // Applied at once, as the findings page's More filters does. Focus is in the dialog now.
    clickButton("Only open");
    expect(window.location.search).toBe("?filters=1&state=open");
    clickButton("Close");
    expect(window.location.search).toBe("?state=open");
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "More filters" })),
    );
    window.history.replaceState({}, "", start);
  });
});

describe("inline error", () => {
  it("shows the server's message and request id", () => {
    render(<ErrorText error={new ApiError(409, "conflict", "It is in use.", "req-7")} />);
    const alert = screen.getByRole("alert");
    expect(within(alert).getByText("It is in use.")).toBeTruthy();
    expect(within(alert).getByText("Request ID: req-7")).toBeTruthy();
  });

  it("shows a generic message, not the exception text, for anything else", () => {
    render(<ErrorText error={new TypeError("Cannot read properties of undefined")} />);
    expect(screen.getByRole("alert").textContent).toBe("Something went wrong.");
  });

  it("shows nothing without an error", () => {
    render(<ErrorText error={null} />);
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("skeletons", () => {
  it("say they are loading, while the shapes stay hidden from screen readers", async () => {
    render(
      <Skeletons className="list">
        <Skeleton height="6rem" />
        <Skeleton height="6rem" />
      </Skeletons>,
    );
    const status = screen.getByRole("status");
    await waitFor(() => expect(status.textContent).toBe("Loading…"));
    expect(status.className).toBe("list");
    expect(status.querySelectorAll('[aria-hidden="true"]')).toHaveLength(2);
  });

  it("take a label of their own, said only once their live region is in place", async () => {
    render(
      <Skeletons label="Loading findings…">
        <Skeleton />
      </Skeletons>,
    );
    // Inserted with its text, a live region is often not announced at all.
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("");
    await waitFor(() => expect(status.textContent).toBe("Loading findings…"));
  });
});

describe("loading", () => {
  it("shows its label at once, and says it once its live region is in place", async () => {
    render(<Loading label="Loading logs…" />);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("");
    expect(screen.getByText("Loading logs…").getAttribute("aria-hidden")).toBe("true");
    await waitFor(() => expect(status.textContent).toBe("Loading logs…"));
  });
});

describe("relative time", () => {
  it("carries the exact time as a tooltip, for screen readers and in dateTime", () => {
    const at = 1_700_000_000;
    const { container } = render(<RelTime at={at} />);
    const time = container.querySelector("time") as HTMLTimeElement;
    expect(time.getAttribute("dateTime")).toBe("2023-11-14T22:13:20.000Z");
    expect(time.title).toBe(formatDateTime(at));
    // Visible: only the relative text. Hidden: the exact time after it.
    expect(screen.getByText(formatRelative(at))).toBe(time);
    const hidden = time.querySelector(".visually-hidden");
    expect(hidden?.textContent).toBe(` (${formatDateTime(at)})`);
  });

  it("says never, or its own word, without a time", () => {
    const { container, rerender } = render(<RelTime at={null} />);
    expect(container.textContent).toBe("never");
    rerender(<RelTime at={0} empty="not yet" />);
    expect(container.textContent).toBe("not yet");
    expect(container.querySelector("time")).toBeNull();
  });

  it("gives no exact time past what a date can hold", () => {
    // The server's "ignore forever" second, i64::MAX / 2.
    const { container } = render(<RelTime at={2 ** 62} />);
    expect(container.querySelector("time")).toBeNull();
    expect(container.textContent).toMatch(/^in /);
  });
});
