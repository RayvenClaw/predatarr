import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { answerDiscard } from "../test/discard";
import { useEffect, useRef, useState } from "react";
import { BrowserRouter, useSearchParams } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { formatDateTime, formatRelative } from "../lib/format";
import { stubResizeObserver } from "../test/resizeObserver";
import {
  Button,
  Checkbox,
  Confirm,
  Dialog,
  ErrorState,
  ErrorText,
  Loading,
  Modal,
  PageHelp,
  Progress,
  RelTime,
  Skeleton,
  Skeletons,
  trackSaveBarHeight,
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

describe("Escape in a dialog", () => {
  it("is taken from the browser, which refuses to be held back twice in a row", async () => {
    const onClose = vi.fn();
    render(
      <Dialog onClose={onClose} aria-label="Held">
        <input aria-label="Text" />
      </Dialog>,
    );
    // fireEvent answers false once the default was prevented: no close request follows.
    expect(fireEvent.keyDown(screen.getByLabelText("Text"), { key: "Escape" })).toBe(false);
    expect(fireEvent.keyDown(screen.getByLabelText("Text"), { key: "Escape" })).toBe(false);
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(fireEvent.keyDown(screen.getByLabelText("Text"), { key: "a" })).toBe(true);
  });

  it("goes to the top dialog only, and not to one a control inside has answered", () => {
    const outer = vi.fn();
    const inner = vi.fn();
    render(
      <Dialog onClose={outer} aria-label="Outer">
        <input
          aria-label="Picker"
          onKeyDown={(e) => {
            if (e.key === "Escape") e.preventDefault();
          }}
        />
        <Dialog onClose={inner} aria-label="Inner">
          <button type="button">Keep</button>
        </Dialog>
      </Dialog>,
    );
    fireEvent.keyDown(screen.getByRole("button", { name: "Keep" }), { key: "Escape" });
    expect(inner).toHaveBeenCalledOnce();
    expect(outer).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByLabelText("Picker"), { key: "Escape" });
    expect(outer).not.toHaveBeenCalled();
  });
});

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

function Editor({
  dismissable,
  dirty,
  busy,
}: {
  dismissable?: boolean;
  dirty?: boolean;
  busy?: boolean;
}) {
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
        busy={busy}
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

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
    render(<Editor dirty />);
    const dialog = screen.getByRole("dialog");
    pressBackdrop(dialog);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    pressEscape(dialog);
    answerDiscard("Keep editing");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    answerDiscard("Keep editing");
    expect(screen.getByRole("dialog")).toBe(dialog);

    pressEscape(dialog);
    answerDiscard("Discard");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("ignores Escape, its close button and the backdrop while its action runs", () => {
    render(<Editor dirty busy />);
    const dialog = screen.getByRole("dialog");
    pressEscape(dialog);
    pressBackdrop(dialog);
    const close = screen.getByRole<HTMLButtonElement>("button", { name: "Close" });
    expect(close.disabled).toBe(true);
    fireEvent.click(close);
    expect(screen.getByRole("dialog")).toBe(dialog);
    // Not even asked: there is nothing to discard that the running save would not keep.
    expect(screen.queryByRole("alertdialog")).toBeNull();
    // Chrome's forced close (a second Escape) still wins.
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens again and asks when the browser closes it regardless with input in it", () => {
    render(<Editor dirty />);
    const dialog = screen.getByRole("dialog") as HTMLDialogElement;
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    dialog.close();
    fireEvent(dialog, new Event("close"));
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(dialog.open).toBe(true);
    expect(screen.getByRole("alertdialog")).toBeTruthy();
  });

  it("follows the browser when it closes regardless with nothing in it", () => {
    render(<Editor />);
    fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: false }));
    expect(screen.queryByRole("dialog")).toBeNull();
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

/**
 * A confirmed action that takes its button away and shows its result, focused, as a restore
 * does; or, with `keep`, leaves the button in place but disabled, as a decision made does.
 */
function Apply({ keep = false }: { keep?: boolean }) {
  const [done, setDone] = useState(false);
  const result = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (done && !keep) result.current?.focus();
  }, [done, keep]);
  return (
    <main id="main" tabIndex={-1}>
      {done && !keep ? (
        <h2 ref={result} tabIndex={-1}>
          Applied
        </h2>
      ) : (
        <Confirm
          trigger={<Button disabled={done}>Apply</Button>}
          title="Apply it?"
          description="It changes things."
          confirmLabel="Apply it"
          confirmVariant="primary"
          onConfirm={async () => setDone(true)}
        />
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

describe("dialog focus", () => {
  it("opens on the field marked data-autofocus rather than the close button", () => {
    render(
      <Modal open onOpenChange={() => {}} title="Add it">
        <input aria-label="Name" data-autofocus />
      </Modal>,
    );
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Name" }));
  });

  it("opens on its first field without a mark, a choice included", () => {
    const { unmount } = render(
      <Modal open onOpenChange={() => {}} title="Rename">
        <p>A sentence.</p>
        <form>
          <input aria-label="Name" />
          <input aria-label="Other" />
        </form>
      </Modal>,
    );
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Name" }));
    unmount();
    render(
      <Modal open onOpenChange={() => {}} title="Move">
        <select aria-label="Move to" />
      </Modal>,
    );
    expect(document.activeElement).toBe(screen.getByRole("combobox", { name: "Move to" }));
  });

  it("stays on the close button when its first control is something to press", () => {
    render(
      <Modal open onOpenChange={() => {}} title="Pick one">
        <button type="button">First</button>
        <input aria-label="Further down" />
      </Modal>,
    );
    expect(document.activeElement).not.toBe(screen.getByRole("textbox"));
    expect(document.activeElement).not.toBe(screen.getByRole("button", { name: "First" }));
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
    clickButton("Elsewhere");
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
    window.history.replaceState({}, "", start);
  });

  it("leaves focus where the page put it once its opener is gone", async () => {
    render(<Apply />);
    clickButton("Apply");
    clickButton("Apply it");
    const done = await screen.findByRole("heading", { name: "Applied" });
    await waitFor(() => expect(document.activeElement).toBe(done));
    // Past the dialog's own hand-off, which used to take focus to the top of the page.
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(document.activeElement).toBe(done);
  });

  it("gives focus to the page when its opener can no longer take it", async () => {
    render(<Apply keep />);
    clickButton("Apply");
    clickButton("Apply it");
    await waitFor(() =>
      expect(screen.getByRole<HTMLButtonElement>("button", { name: "Apply" }).disabled).toBe(true),
    );
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
  });

  it("keeps focus in the dialog beneath when what a nested one removed was its trigger", async () => {
    // Titles → an item's aliases → Delete one: the row goes, with the Confirm and its trigger.
    function Aliases() {
      const [rows, setRows] = useState([1, 2]);
      return (
        <main id="main" tabIndex={-1}>
          <Modal open onOpenChange={() => {}} title="Titles of Heat">
            <ul>
              {rows.map((r) => (
                <li key={r}>
                  <Confirm
                    trigger={<Button>Delete title {r}</Button>}
                    title={`Delete title ${r}?`}
                    description="It is no longer used."
                    confirmLabel="Delete"
                    onConfirm={async () => setRows((rs) => rs.filter((x) => x !== r))}
                  />
                </li>
              ))}
            </ul>
          </Modal>
        </main>
      );
    }
    render(<Aliases />);
    const outer = screen.getByRole("dialog", { name: "Titles of Heat" });
    clickButton("Delete title 1");
    const confirm = await screen.findByRole("alertdialog", { name: "Delete title 1?" });
    fireEvent.click(within(confirm).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    // The page behind both is inert in a browser: #main cannot take it, the open dialog can.
    await waitFor(() => expect(outer.contains(document.activeElement)).toBe(true));
    expect(document.activeElement).toBe(within(outer).getByRole("button", { name: "Close" }));
  });

  it("gives focus to the page when nothing had it as the dialog opened", async () => {
    // A dialog held in the URL that opens with the page the user arrives on (a link to
    // /findings?item=N): the link that had focus went with the page it was on.
    function Arrived() {
      const [open, setOpen] = useState(true);
      return (
        <main id="main" tabIndex={-1}>
          {open && (
            <Dialog onClose={() => setOpen(false)} aria-label="Item">
              <Button onClick={() => setOpen(false)}>Close item</Button>
            </Dialog>
          )}
        </main>
      );
    }
    (document.activeElement as HTMLElement | null)?.blur();
    expect(document.activeElement).toBe(document.body);
    render(<Arrived />);
    clickButton("Close item");
    await waitFor(() => expect(document.activeElement?.id).toBe("main"));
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

describe("checkbox", () => {
  it("is described by its hint and then by text elsewhere it is told of", () => {
    const box = (describedBy?: string) => (
      <>
        <Checkbox
          label="Allow plain HTTP"
          hint="For the same host."
          checked
          onChange={() => {}}
          describedBy={describedBy}
        />
        <p id="warning">The key goes unencrypted.</p>
      </>
    );
    const { rerender } = render(box("warning"));
    expect(
      screen.getByRole("checkbox", {
        name: "Allow plain HTTP",
        description: "For the same host. The key goes unencrypted.",
      }),
    ).toBeTruthy();
    rerender(box());
    expect(
      screen.getByRole("checkbox", { name: "Allow plain HTTP", description: "For the same host." }),
    ).toBeTruthy();
  });
});

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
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

  describe("while the shared clock lags behind the real time", () => {
    afterEach(() => void vi.useRealTimers());

    /** A mounted RelTime starts the clock; 20 s on, no tick has come yet. */
    function lagging() {
      vi.useFakeTimers();
      render(<RelTime at={1} />);
      vi.advanceTimersByTime(20_000);
      return Date.now() / 1000;
    }

    it("says a thing that just happened happened, though it is newer than the clock", () => {
      const now = lagging();
      const { container } = render(<RelTime at={now - 2} />);
      expect(container.querySelector("time")?.childNodes[0]?.textContent).toBe("just now");
    });

    it("says a time still to come is to come, on either side of the clock", () => {
      const now = lagging();
      for (const at of [now + 5, now - 25]) {
        const { container } = render(<RelTime at={at} upcoming />);
        expect(container.querySelector("time")?.childNodes[0]?.textContent).toBe("in a moment");
      }
    });
  });
});

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

describe("save bar height", () => {
  // Discard remounts the instance settings form, bar and all, through its key.
  function Form({ version }: { version: number }) {
    return (
      <form key={version} aria-label="Settings">
        <input aria-label="Max attempts" />
        <div ref={trackSaveBarHeight}>
          <button type="submit">Save</button>
        </div>
      </form>
    );
  }

  it("keeps the bar's height on its parent, for the fields above to keep clear of", () => {
    const observed = stubResizeObserver();
    const { rerender, unmount } = render(<Form version={1} />);
    const form = () => screen.getByRole("form", { name: "Settings" });
    const bar = () => screen.getByRole("button", { name: "Save" }).parentElement;
    const height = (el: HTMLElement) => el.style.getPropertyValue("--save-bar-h");
    const [first] = observed;
    expect(observed).toHaveLength(1);
    expect(first?.targets).toEqual([bar()]);

    // Wrapped to two rows on a phone.
    first?.report(93.5);
    expect(height(form())).toBe("93.5px");
    // Hidden with its tab: the stylesheet's one-row default.
    first?.report(0);
    expect(height(form())).toBe("");
    first?.report(62);
    expect(height(form())).toBe("62px");

    // A new form gets a new observer; the old one stops and leaves its form as it found it.
    const old = form();
    rerender(<Form version={2} />);
    expect(first?.disconnected).toBe(true);
    expect(height(old)).toBe("");
    const second = observed[1];
    expect(second?.targets).toEqual([bar()]);
    second?.report(78);
    expect(height(form())).toBe("78px");

    const last = form();
    unmount();
    expect(second?.disconnected).toBe(true);
    expect(height(last)).toBe("");
  });
});

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

describe("PageHelp", () => {
  it("is folded on every visit, the first too, and opens when asked", () => {
    const page = () => (
      <PageHelp>
        <p>Each row is a movie.</p>
      </PageHelp>
    );
    const view = render(page());
    const details = view.container.querySelector("details") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    expect(screen.getByText("How this page works")).toBeTruthy();
    expect(screen.queryByText("Each row is a movie.")).toBeNull();
    details.open = true;
    fireEvent(details, new Event("toggle"));
    expect(screen.getByText("Each row is a movie.")).toBeTruthy();
    view.unmount();

    // Opened once, it is folded again the next time the page opens.
    const again = render(page());
    expect((again.container.querySelector("details") as HTMLDetailsElement).open).toBe(false);
  });
});

describe("a button that keeps its focus", () => {
  it("stays focusable while disabled, and does nothing when pressed", () => {
    const click = vi.fn();
    const submit = vi.fn((e: { preventDefault: () => void }) => e.preventDefault());
    render(
      <form onSubmit={submit}>
        <Button type="submit" keepFocus disabled onClick={click}>
          Save
        </Button>
      </form>,
    );
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
    expect(submit).not.toHaveBeenCalled();
  });
});

describe("ErrorState", () => {
  const error = new ApiError(502, "unknown", "Could not reach the server.", "req-1");

  it("takes the place of what failed to load, with a retry", () => {
    const retry = vi.fn();
    render(<ErrorState error={error} onRetry={retry} />);
    expect(screen.getByRole("alert").textContent).toContain("Could not load this");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it("is a line, not a block, when only a refresh of what is shown failed", () => {
    const retry = vi.fn();
    render(<ErrorState stale error={error} onRetry={retry} />);
    expect(screen.queryByText("Could not load this")).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("Could not reach the server.");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(retry).toHaveBeenCalledOnce();
  });
});
