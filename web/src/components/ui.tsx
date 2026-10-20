import * as AlertDialog from "@radix-ui/react-alert-dialog";
import * as Dialog from "@radix-ui/react-dialog";
import {
  useEffect,
  useId,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type HTMLAttributes,
  type ReactNode,
  type Ref,
  type SelectHTMLAttributes,
} from "react";
import { Link } from "react-router";
import { ApiError } from "../api/client";
import s from "./ui.module.css";

export { s as ui };

export const cx = (...names: (string | false | null | undefined)[]) =>
  names.filter(Boolean).join(" ");

type Variant = "primary" | "secondary" | "danger" | "ghost";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: "sm" | "md";
  icon?: boolean;
  busy?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

export function buttonClass(variant: Variant = "secondary", size: "sm" | "md" = "md") {
  return cx(
    s.button,
    variant === "primary" && s.primary,
    variant === "danger" && s.danger,
    variant === "ghost" && s.ghost,
    size === "sm" && s.sm,
  );
}

export function Button({
  variant = "secondary",
  size = "md",
  icon = false,
  busy = false,
  className,
  children,
  disabled,
  type = "button",
  ...rest
}: ButtonProps) {
  return (
    <button
      type={type}
      className={cx(buttonClass(variant, size), icon && s.iconButton, className)}
      disabled={disabled || busy}
      aria-busy={busy || undefined}
      {...rest}
    >
      {busy && <span className={s.spinner} aria-hidden="true" />}
      {children}
    </button>
  );
}

export type Tone = "ok" | "warn" | "danger" | "neutral" | "info" | "outline";

/** A status chip. Always text, optionally with a glyph, so colour is never the only signal. */
export function Chip({
  tone = "neutral",
  icon,
  children,
  title,
}: {
  tone?: Tone;
  icon?: string;
  children: ReactNode;
  title?: string;
}) {
  return (
    <span className={cx(s.chip, s[`tone-${tone}`])} title={title}>
      {icon && (
        <span className={s.chipIcon} aria-hidden="true">
          {icon}
        </span>
      )}
      {children}
    </span>
  );
}

export function Lang({ code, title }: { code: string; title?: string }) {
  return (
    <span className={s.lang} title={title}>
      {code}
    </span>
  );
}

export function Card({
  children,
  className,
  ...rest
}: { children: ReactNode; className?: string } & HTMLAttributes<HTMLElement>) {
  return (
    <section className={cx(s.card, className)} {...rest}>
      {children}
    </section>
  );
}

/** The browser tab names the page, so several open tabs and the history can be told apart. */
export function useDocumentTitle(title: string | undefined) {
  useEffect(() => {
    if (title) document.title = `${title} · predatarr`;
  }, [title]);
}

/** A page above the current one in the breadcrumb trail. */
export interface Crumb {
  label: string;
  to: string;
}

/** Where the page sits: its parent pages as links, ending with the page itself. */
function Breadcrumbs({ crumbs, current }: { crumbs: Crumb[]; current: ReactNode }) {
  return (
    <nav aria-label="Breadcrumb" className={s.crumbs}>
      <ol>
        {crumbs.map((c) => (
          <li key={c.to}>
            <Link to={c.to}>{c.label}</Link>
            <span className={s.crumbSep} aria-hidden="true">
              /
            </span>
          </li>
        ))}
        <li>
          <span aria-current="page" className={s.crumbCurrent}>
            {current}
          </span>
        </li>
      </ol>
    </nav>
  );
}

export function PageHeader({
  title,
  description,
  actions,
  crumbs,
}: {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  /** The pages above this one, outermost first. Top-level pages have none. */
  crumbs?: Crumb[];
}) {
  useDocumentTitle(typeof title === "string" ? title : undefined);
  return (
    <header className={s.pageHeader}>
      <div>
        {crumbs && crumbs.length > 0 && <Breadcrumbs crumbs={crumbs} current={title} />}
        <h1>{title}</h1>
        {description && <p>{description}</p>}
      </div>
      {actions && <div className={s.actions}>{actions}</div>}
    </header>
  );
}

export function Spinner({ large = false, label }: { large?: boolean; label?: string }) {
  return (
    <span
      className={cx(s.spinner, large && s.spinnerLg)}
      role={label ? "status" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    />
  );
}

export function Loading({ label = "Loading…" }: { label?: string }) {
  return (
    <div className={s.center} role="status">
      <Spinner large />
      <span>{label}</span>
    </div>
  );
}

export function Skeleton({ height = "1rem", width = "100%" }: { height?: string; width?: string }) {
  return <span className={s.skeleton} style={{ height, width }} aria-hidden="true" />;
}

export function RequestId({ error }: { error: unknown }) {
  if (!(error instanceof ApiError) || !error.requestId) return null;
  return <span className={s.requestId}>Request ID: {error.requestId}</span>;
}

/** A recoverable failure with the server's message, request id and a retry button. */
export function ErrorState({
  error,
  onRetry,
  title = "Could not load this",
}: {
  error: unknown;
  onRetry?: () => void;
  title?: string;
}) {
  return (
    <div className={s.state} role="alert">
      <span className={s.stateTitle}>{title}</span>
      <span>{error instanceof ApiError ? error.message : "Something went wrong."}</span>
      <RequestId error={error} />
      {onRetry && <Button onClick={onRetry}>Retry</Button>}
    </div>
  );
}

/** Inline error under a form or action. */
export function ErrorText({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <p className={s.errorText} role="alert">
      <span>{error instanceof ApiError ? error.message : String(error)}</span>
      <RequestId error={error} />
    </p>
  );
}

export function EmptyState({
  title,
  children,
  action,
}: {
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className={s.state}>
      <span className={s.stateTitle}>{title}</span>
      {children && <span>{children}</span>}
      {action}
    </div>
  );
}

export function Alert({
  tone = "warn",
  icon = "!",
  children,
  role,
}: {
  tone?: "warn" | "danger" | "info" | "ok";
  icon?: string;
  children: ReactNode;
  role?: "alert" | "status";
}) {
  return (
    <div className={cx(s.alert, s[`tone-${tone}`])} role={role}>
      <span aria-hidden="true">{icon}</span>
      <div className={s.alertBody}>{children}</div>
    </div>
  );
}

export interface FieldControlProps {
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
}

/** Label + control + hint + error, wired with ids for assistive tech. */
export function Field({
  label,
  hint,
  error,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  error?: ReactNode;
  children: (props: FieldControlProps) => ReactNode;
}) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errId = `${id}-err`;
  const describedBy = [hint ? hintId : null, error ? errId : null].filter(Boolean).join(" ");
  return (
    <div className={s.field}>
      <label className={s.label} htmlFor={id}>
        {label}
      </label>
      {children({
        id,
        "aria-describedby": describedBy || undefined,
        "aria-invalid": error ? true : undefined,
      })}
      {hint && (
        <span id={hintId} className={s.hint}>
          {hint}
        </span>
      )}
      {error && (
        <span id={errId} className={s.fieldError}>
          {error}
        </span>
      )}
    </div>
  );
}

export function Select({
  className,
  ...rest
}: SelectHTMLAttributes<HTMLSelectElement> & { ref?: Ref<HTMLSelectElement> }) {
  return <select className={cx(s.select, className)} {...rest} />;
}

export function Checkbox({
  label,
  hint,
  checked,
  onChange,
  disabled,
}: {
  label: ReactNode;
  hint?: ReactNode;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className={s.field}>
      <label className={s.check} htmlFor={id}>
        <input
          id={id}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          aria-describedby={hint ? `${id}-hint` : undefined}
          onChange={(e) => onChange(e.target.checked)}
        />
        <span>{label}</span>
      </label>
      {hint && (
        <span id={`${id}-hint`} className={s.hint}>
          {hint}
        </span>
      )}
    </div>
  );
}

/** Modal dialog with a title, optional description and footer. */
export function Modal({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  wide = false,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
}) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className={s.overlay} />
        <Dialog.Content
          className={cx(s.dialog, wide && s.dialogWide)}
          {...(description ? {} : { "aria-describedby": undefined })}
        >
          <div className={s.dialogHeader}>
            <div>
              <Dialog.Title asChild>
                <h2>{title}</h2>
              </Dialog.Title>
              {description && (
                <Dialog.Description className={s.dialogDescription}>
                  {description}
                </Dialog.Description>
              )}
            </div>
            <Dialog.Close asChild>
              <Button variant="ghost" icon size="sm" aria-label="Close">
                ✕
              </Button>
            </Dialog.Close>
          </div>
          {children}
          {footer && <div className={s.dialogFooter}>{footer}</div>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * Destructive confirmation. `onConfirm` may throw; the error stays in the dialog.
 */
export function Confirm({
  trigger,
  title,
  description,
  confirmLabel,
  onConfirm,
}: {
  trigger: ReactNode;
  title: string;
  description: ReactNode;
  confirmLabel: string;
  onConfirm: () => Promise<unknown>;
}) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  return (
    <AlertDialog.Root
      open={open}
      onOpenChange={(o) => {
        setOpen(o);
        if (o) setError(null);
      }}
    >
      <AlertDialog.Trigger asChild ref={triggerRef}>
        {trigger}
      </AlertDialog.Trigger>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className={s.overlay} />
        <AlertDialog.Content
          className={s.dialog}
          onCloseAutoFocus={(e) => {
            // What it removed may have been the button that opened it (a revoked key's row):
            // keep keyboard focus in the page rather than dropping it to <body>.
            if (triggerRef.current?.isConnected) return;
            e.preventDefault();
            document.getElementById("main")?.focus();
          }}
        >
          <div>
            <AlertDialog.Title asChild>
              <h2>{title}</h2>
            </AlertDialog.Title>
            <AlertDialog.Description className={s.dialogDescription}>
              {description}
            </AlertDialog.Description>
          </div>
          <ErrorText error={error} />
          <div className={s.dialogFooter}>
            <AlertDialog.Cancel asChild>
              <Button>Cancel</Button>
            </AlertDialog.Cancel>
            <Button
              variant="danger"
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
                  },
                );
              }}
            >
              {confirmLabel}
            </Button>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

export function Progress({ value, max, label }: { value: number; max: number; label: string }) {
  const pct = max > 0 ? Math.min(100, Math.round((value / max) * 100)) : 0;
  return (
    <div
      className={s.progress}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={max || undefined}
      aria-valuenow={max > 0 ? value : undefined}
    >
      <div className={s.progressBar} style={{ width: max > 0 ? `${pct}%` : "30%" }} />
    </div>
  );
}

/** A row of headline figures. `flat` when it sits inside a card. */
export function Tiles({
  label,
  flat = false,
  children,
}: {
  label: string;
  flat?: boolean;
  children: ReactNode;
}) {
  return (
    <ul className={cx(s.tiles, flat && s.tilesFlat)} aria-label={label}>
      {children}
    </ul>
  );
}

/** One headline figure with a line of context. */
export function Tile({
  label,
  value,
  note,
}: {
  label: string;
  value: ReactNode;
  note?: ReactNode;
}) {
  return (
    <li className={s.tile}>
      <span className={s.tileLabel}>{label}</span>
      <span className={s.tileValue}>{value}</span>
      {note && <span className={s.tileNote}>{note}</span>}
    </li>
  );
}
