import { type ReactNode, useEffect, useState } from "react";
import { ApiError, errorMessage } from "../../api/client";
import { StatusIcon } from "../icons";
import { cx } from "./cx";
import { Button } from "./Button";
import s from "../ui.module.css";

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

/** How long a new loading status stays empty before it says what loads. */
const ANNOUNCE_AFTER_MS = 100;

/**
 * `text`, but only from a moment after mount. Screen readers announce changes to a live region,
 * not what it holds when it is inserted, so a status that mounts with its message often stays
 * silent; and a load done sooner than this is not worth announcing.
 */
export function useLateText(text: string) {
  const [shown, setShown] = useState("");
  useEffect(() => {
    const timer = setTimeout(() => setShown(text), ANNOUNCE_AFTER_MS);
    return () => clearTimeout(timer);
  }, [text]);
  return shown;
}

/**
 * A spinner and its words. `inline` is for one inside a card after other content: small and
 * at the content's start edge, where the page-sized centred one left a wide empty block.
 */
export function Loading({
  label = "Loading…",
  inline = false,
}: {
  label?: string;
  inline?: boolean;
}) {
  const said = useLateText(label);
  return (
    <div className={inline ? s.loadingInline : s.center}>
      <Spinner large={!inline} />
      {/* Seen at once; heard from the status beside it once that is in place. */}
      <span aria-hidden="true">{label}</span>
      <span className="visually-hidden" role="status">
        {said}
      </span>
    </div>
  );
}

export function Skeleton({ height = "1rem", width = "100%" }: { height?: string; width?: string }) {
  return <span className={s.skeleton} style={{ height, width }} aria-hidden="true" />;
}

/**
 * Placeholder shapes while something first loads. Screen readers hear `label`, as they hear
 * Loading's text, once the status is in place; the shapes are hidden from them. No aria-busy:
 * on a live region it lets them hold back the very announcement this exists for.
 */
export function Skeletons({
  label = "Loading…",
  className,
  children,
}: {
  label?: string;
  className?: string;
  children: ReactNode;
}) {
  const said = useLateText(label);
  return (
    <div className={className} role="status">
      <span className="visually-hidden">{said}</span>
      {children}
    </div>
  );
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
  stale = false,
}: {
  error: unknown;
  onRetry?: () => void;
  title?: string;
  /**
   * What loaded before is still on screen, and only a refresh (a poll, a live update) failed: a
   * line above it says so, instead of a block that pushes the data down at every network blip.
   */
  stale?: boolean;
}) {
  if (stale) {
    return (
      <div className={s.refreshFailed}>
        <ErrorText error={error} />
        {onRetry && (
          <Button size="sm" onClick={onRetry}>
            Retry
          </Button>
        )}
      </div>
    );
  }
  return (
    <div className={s.state} role="alert">
      <span className={s.stateTitle}>{title}</span>
      <span>{errorMessage(error)}</span>
      <RequestId error={error} />
      {onRetry && <Button onClick={onRetry}>Retry</Button>}
    </div>
  );
}

/**
 * Inline error under a form or action: the server's message and request id. Anything else (a
 * bug in the page, not a server answer) gets a generic message, as in ErrorState.
 */
export function ErrorText({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <p className={s.errorText} role="alert">
      <span>{errorMessage(error)}</span>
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

/** A filtered list came back empty: the same words everywhere, and the way out beside them. */
export function NoMatches({
  onClear,
  children = "Try another search or clear the filters.",
}: {
  onClear: () => void;
  children?: ReactNode;
}) {
  return (
    <EmptyState title="Nothing matches" action={<Button onClick={onClear}>Clear filters</Button>}>
      {children}
    </EmptyState>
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
      <span aria-hidden="true">
        <StatusIcon mark={icon} />
      </span>
      <div className={s.alertBody}>{children}</div>
    </div>
  );
}
