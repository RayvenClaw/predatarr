import {
  type HTMLAttributes,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  cloneElement,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useHref, useLocation, useNavigate } from "react-router";
import { LEAVE_MESSAGE, guarding, noteEntry, setLeavePrompt, useDirtyGuard } from "../../lib/hooks";
import { cx } from "./cx";
import { Button } from "./Button";
import { ErrorText } from "./Feedback";
import s from "../ui.module.css";

/** What can take focus with a click or Tab. */
const FOCUSABLE =
  'button:not(:disabled), input:not(:disabled):not([type="hidden"]), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';

/** A field that brings up a phone's keyboard. */
const TYPED =
  'input:not([type="hidden"], [type="checkbox"], [type="radio"], [type="range"], [type="file"]), textarea';

/**
 * The field a dialog opens on: the one marked, else the first control outside its header, if that
 * takes text or a choice. A dialog of things to press starts on the ✕.
 */
function firstField(dialog: HTMLElement): HTMLElement | null {
  const marked = dialog.querySelector<HTMLElement>("[data-autofocus]");
  if (marked) return marked;
  const first = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].find(
    (el) => !el.closest(`.${s.dialogHeader}`),
  );
  return first?.matches(`${TYPED}, select`) ? first : null;
}

/**
 * Focuses the dialog's first field. Not on a touch screen in a form of more than two fields: the
 * keyboard would come up over the half of it the user has not seen yet; a tap brings it.
 */
function focusFirstField(dialog: HTMLElement): boolean {
  const field = firstField(dialog);
  if (
    !field ||
    (field.matches(TYPED) &&
      dialog.querySelectorAll(TYPED).length > 2 &&
      window.matchMedia("(pointer: coarse)").matches)
  )
    return false;
  field.focus();
  return true;
}

/** True when a click on a `<dialog>` landed on its backdrop rather than on the dialog. */
function onBackdrop(e: MouseEvent<HTMLDialogElement>) {
  if (e.target !== e.currentTarget) return false;
  const r = e.currentTarget.getBoundingClientRect();
  return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
}

/**
 * A modal `<dialog>`, mounted while open. The browser keeps focus inside it, makes the page
 * behind it inert and asks to close it on Escape; a click on the backdrop asks too unless
 * `dismissable` is false. It opens with focus on its first field (`firstField`), else on the first
 * focusable element. Closing puts focus back on what opened it while that can take it.
 * Otherwise focus stays where the page put it meanwhile (a result, or the new page after a link
 * in the dialog), and goes to the page itself (or into a dialog still open beneath this one) only
 * when it went down with the dialog. A dialog held in the query string (a drawer's `?item=`, an
 * editor's `?edit=1`) changes only that on closing, so it returns to its opener.
 */
export function Dialog({
  onClose,
  onClosed,
  dismissable = true,
  guarded = false,
  children,
  ...rest
}: {
  /** Asked to close (Escape, or the backdrop); the owner may refuse by keeping it mounted. */
  onClose: () => void;
  /**
   * The browser closed it regardless, on a close request that came past the Escape handled here
   * (a phone's Back, or Escape with focus outside it). The owner must unmount it. Defaults to
   * `onClose`.
   */
  onClosed?: () => void;
  dismissable?: boolean;
  /**
   * Closing would lose unsaved input: when the browser closes it regardless (a phone's Back), it
   * opens again at once and asks through `onClose`.
   */
  guarded?: boolean;
  children: ReactNode;
} & HTMLAttributes<HTMLDialogElement>) {
  const ref = useRef<HTMLDialogElement>(null);
  const pressed = useRef(false);
  // Read by the browser's close event, which outlives any one render.
  const latest = useRef({ onClose, onClosed, guarded });
  useLayoutEffect(() => {
    latest.current = { onClose, onClosed, guarded };
  });
  // The owner was already told this close happened (a close request that could not be refused).
  const told = useRef(false);

  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    const opener = document.activeElement;
    // The path alone: the query string also changes when such a dialog closes, or as its filters
    // apply, and the user is still on the page that opened it.
    const page = () => window.location.pathname;
    const from = page();
    dialog.showModal();
    // showModal focuses the first focusable element, which in a Modal is its ✕.
    focusFirstField(dialog);
    let unmounting = false;
    const onNativeClose = () => {
      if (unmounting || told.current) return;
      const now = latest.current;
      if (now.guarded) {
        dialog.showModal();
        now.onClose();
      } else (now.onClosed ?? now.onClose)();
    };
    dialog.addEventListener("close", onNativeClose);
    return () => {
      unmounting = true;
      dialog.removeEventListener("close", onNativeClose);
      dialog.close();
      // Once this commit is done: what it removed may have been the opener (a revoked key's
      // row), or disabled it (a decision made), and the page may have moved focus itself. After
      // a link in it (the nav drawer, Go to) the user is on a new page, which takes focus.
      setTimeout(() => {
        const at = document.activeElement;
        // Nothing holds focus: it went down with the dialog, or dropped to <body>.
        const lost = !at || at === document.body || dialog.contains(at);
        // <body> is no opener: nothing had focus, as when the dialog opened with the page the
        // user arrived on (a link to /findings?item=N, which went with the page it was on).
        if (
          page() === from &&
          opener instanceof HTMLElement &&
          opener !== document.body &&
          opener.isConnected &&
          !opener.matches(":disabled")
        ) {
          opener.focus();
          if (document.activeElement === opener) return;
        }
        if (!lost) return;
        // A dialog still open beneath this one (a Confirm in a Modal) keeps the page inert, so
        // focus goes back into that dialog: its first field, else its first control.
        const beneath = [...document.querySelectorAll<HTMLDialogElement>("dialog[open]")].at(-1);
        if (beneath && focusFirstField(beneath)) return;
        const target = beneath
          ? beneath.querySelector<HTMLElement>(FOCUSABLE)
          : document.getElementById("main");
        target?.focus();
      });
    };
  }, []);

  // Events from a nested dialog bubble through the React tree; each one acts on its own only.
  return createPortal(
    <dialog
      ref={ref}
      {...rest}
      onCancel={(e) => {
        if (e.target !== e.currentTarget) return;
        // The browser closes it whatever is said here; a guarded one opens again on its close.
        if (!e.cancelable) {
          if (guarded) return;
          told.current = true;
          return (onClosed ?? onClose)();
        }
        e.preventDefault();
        onClose();
      }}
      // Before the browser's own close request: Chrome lets a page refuse only one of those per
      // click, and then closes the dialog whatever its guards say.
      onKeyDown={(e) => {
        if (e.key !== "Escape" || e.defaultPrevented) return;
        if (!e.currentTarget.contains(e.target as Node)) return;
        e.preventDefault();
        onClose();
      }}
      onPointerDown={(e) => {
        pressed.current = dismissable && onBackdrop(e);
      }}
      onClick={(e) => {
        if (pressed.current && onBackdrop(e)) onClose();
        pressed.current = false;
      }}
    >
      {children}
    </dialog>,
    document.body,
  );
}

const DISCARD_MESSAGE = "Close without saving? Your changes will be lost.";

/**
 * Asks in the app's own dialog before a navigation drops unsaved changes (useLeaveGuard, a dirty
 * Modal): a link to another page, Back or Forward (installBackGuard), a jump (leaveThen). Without
 * a data router, whose code would weigh 18 kB on every first load for this alone.
 */
export function LeavePrompt() {
  const navigate = useNavigate();
  const location = useLocation();
  // This page's path as links spell it, base path included.
  const here = useHref(location.pathname);
  const [pending, setPending] = useState<(() => void) | null>(null);
  useEffect(() => noteEntry(), [location.key]);

  useEffect(() => {
    const onClick = (e: globalThis.MouseEvent) => {
      if (!guarding() || e.defaultPrevented) return;
      if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = e.target instanceof Element ? e.target.closest("a[href]") : null;
      if (!(a instanceof HTMLAnchorElement) || a.target === "_blank" || a.hasAttribute("download"))
        return;
      // A fragment (the skip link) stays in this document; its pathname says otherwise, as
      // <base href> resolves "#main" against the app's root.
      if (a.getAttribute("href")?.startsWith("#")) return;
      // Another site opens elsewhere; the same page (a tab, a dialog) keeps the form.
      if (a.origin !== window.location.origin || a.pathname === here) return;
      e.preventDefault();
      e.stopPropagation();
      const to = new URL(a.href);
      const base = new URL(document.baseURI).pathname.replace(/\/$/, "");
      const path = to.pathname.startsWith(base)
        ? to.pathname.slice(base.length) || "/"
        : to.pathname;
      setPending(() => () => void navigate(path + to.search + to.hash));
    };
    // Capture: before the router's own click handler. Back is held by installBackGuard.
    document.addEventListener("click", onClick, true);
    setLeavePrompt((go) => setPending(() => go));
    return () => {
      document.removeEventListener("click", onClick, true);
      setLeavePrompt(null);
    };
  }, [here, navigate]);

  const id = useId();
  if (!pending) return null;
  return (
    <Dialog
      role="alertdialog"
      dismissable={false}
      onClose={() => setPending(null)}
      className={s.dialog}
      aria-labelledby={`${id}-title`}
    >
      <h2 id={`${id}-title`}>{LEAVE_MESSAGE}</h2>
      <div className={s.dialogFooter}>
        <Button onClick={() => setPending(null)}>Stay</Button>
        <Button
          variant="danger"
          onClick={() => {
            setPending(null);
            pending();
          }}
        >
          Leave
        </Button>
      </div>
    </Dialog>
  );
}

/** Modal dialog with a title, optional description and footer. */
/**
 * A question before input is thrown away, in the app's own dialog rather than the browser's,
 * which ignores the theme. `ask` takes what to do on yes; render `question` in the dialog it
 * guards, which stays open beneath it.
 */
export function useDiscardQuestion(message: string, discardLabel = "Discard") {
  const [discard, setDiscard] = useState<(() => void) | null>(null);
  const id = useId();
  const question = discard && (
    <Dialog
      role="alertdialog"
      dismissable={false}
      onClose={() => setDiscard(null)}
      className={s.dialog}
      aria-labelledby={`${id}-title`}
    >
      <h2 id={`${id}-title`}>{message}</h2>
      <div className={s.dialogFooter}>
        <Button onClick={() => setDiscard(null)}>Keep editing</Button>
        <Button
          variant="danger"
          onClick={() => {
            setDiscard(null);
            discard();
          }}
        >
          {discardLabel}
        </Button>
      </div>
    </Dialog>
  );
  return { ask: (then: () => void) => setDiscard(() => then), question };
}

export function Modal({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  wide = false,
  full = false,
  dismissable = true,
  dirty = false,
  discardQuestion = DISCARD_MESSAGE,
  discardLabel,
  busy = false,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  /** Most of a desktop screen, for a list of long names (Search all NZBs). */
  full?: boolean;
  /** False: a click beside it (on the backdrop) does nothing. Escape and ✕ still close it. */
  dismissable?: boolean;
  /** It holds unsaved input: the backdrop does nothing and Escape or ✕ ask before discarding. */
  dirty?: boolean;
  /** What `dirty` asks, and the button that says yes, for what is lost is no unsaved input. */
  discardQuestion?: string;
  discardLabel?: string;
  /**
   * Its action runs (a save): Escape, ✕ and the backdrop do nothing, as in Confirm, since closing
   * could not stop it. A footer's own Cancel should be disabled meanwhile.
   */
  busy?: boolean;
}) {
  const id = useId();
  // Navigating away (the quick-jump palette) would drop it with the page: ask first there too.
  useDirtyGuard(open && dirty);
  const discard = useDiscardQuestion(discardQuestion, discardLabel);
  if (!open) return null;
  const requestClose = () => {
    if (busy) return;
    if (dirty) discard.ask(() => onOpenChange(false));
    else onOpenChange(false);
  };
  return (
    <Dialog
      onClose={requestClose}
      onClosed={() => onOpenChange(false)}
      dismissable={dismissable && !dirty && !busy}
      // Unsaved input only: while a save runs the browser's close is followed and the result is
      // reported where the dialog was opened.
      guarded={dirty && !busy}
      className={cx(s.dialog, wide && s.dialogWide, full && s.dialogFull)}
      aria-labelledby={`${id}-title`}
      aria-describedby={description ? `${id}-desc` : undefined}
    >
      <div className={s.dialogHeader}>
        <div>
          <h2 id={`${id}-title`}>{title}</h2>
          {description && (
            <p id={`${id}-desc`} className={s.dialogDescription}>
              {description}
            </p>
          )}
        </div>
        <Button
          variant="ghost"
          icon
          size="sm"
          aria-label="Close"
          disabled={busy}
          onClick={requestClose}
        >
          ✕
        </Button>
      </div>
      {children}
      {footer && <div className={s.dialogFooter}>{footer}</div>}
      {discard.question}
    </Dialog>
  );
}

/**
 * Confirmation of a consequential action, destructive unless `confirmVariant` says otherwise.
 * `onConfirm` may throw; the error stays in the dialog. While it runs, Cancel and Escape do
 * nothing, since they could not undo it. The wording follows the props while the dialog is open;
 * a caller whose action may change under it records what was offered in `onOpen` and words the
 * dialog from that.
 */
export function Confirm({
  trigger,
  title,
  description,
  confirmLabel,
  confirmVariant = "danger",
  onOpen,
  onConfirm,
  shown = false,
  onHide,
}: {
  /** The button that opens it; it gets an `onClick`. Without one, `shown` opens it. */
  trigger?: ReactElement<{ onClick?: () => void }>;
  /** For an action chosen elsewhere (a menu item): whether it shows, and what closing calls. */
  shown?: boolean;
  onHide?: () => void;
  title: string;
  description: ReactNode;
  confirmLabel: string;
  /** "primary" for an action that destroys nothing, e.g. undoing a block. */
  confirmVariant?: "danger" | "primary";
  /** Called as the trigger opens the dialog. */
  onOpen?: () => void;
  onConfirm: () => Promise<unknown>;
}) {
  const [own, setOwn] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const id = useId();
  const open = trigger ? own : shown;
  const setOpen = (to: boolean) => {
    if (trigger) setOwn(to);
    else if (!to) {
      setError(null);
      onHide?.();
    }
  };
  return (
    <>
      {trigger &&
        cloneElement(trigger, {
          onClick: () => {
            onOpen?.();
            setError(null);
            setOpen(true);
          },
        })}
      {open && (
        <Dialog
          role="alertdialog"
          dismissable={false}
          onClose={() => {
            if (!busy) setOpen(false);
          }}
          onClosed={() => setOpen(false)}
          className={s.dialog}
          aria-labelledby={`${id}-title`}
          aria-describedby={`${id}-desc`}
        >
          <div>
            <h2 id={`${id}-title`}>{title}</h2>
            <p id={`${id}-desc`} className={s.dialogDescription}>
              {description}
            </p>
          </div>
          <ErrorText error={error} />
          <div className={s.dialogFooter}>
            <Button disabled={busy} onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button
              variant={confirmVariant}
              busy={busy}
              onClick={() => {
                setBusy(true);
                setError(null);
                onConfirm().then(
                  () => {
                    setBusy(false);
                    setOpen(false);
                  },
                  (e: unknown) => {
                    setBusy(false);
                    setError(e);
                    // The browser may have closed it meanwhile; the failure must still show.
                    setOpen(true);
                  },
                );
              }}
            >
              {confirmLabel}
            </Button>
          </div>
        </Dialog>
      )}
    </>
  );
}
