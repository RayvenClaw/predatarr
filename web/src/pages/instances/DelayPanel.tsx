import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, ApiError, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import { Alert, Button, Chip, Confirm, cx, ErrorState, RelTime, ui } from "../../components/ui";
import { arrErrorText, formatCount, formatDuration, NO_VALUE } from "../../lib/format";
import s from "./Instances.module.css";

/**
 * The delay profile for items that want another language (docs/specs/arr-delay-profiles.md):
 * which assignment tags it covers, the bypass score, and what a write would change.
 */
export function DelayPanel({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const params = { params: { path: { id: inst.id } } };
  const key = ["delay", inst.id];
  const plan = useQuery({
    queryKey: key,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/instances/{id}/delay", { ...params, signal })),
    retry: false,
  });
  const apply = useMutation({
    mutationFn: (plan_hash: string) =>
      unwrap(api.POST("/api/v1/instances/{id}/delay/apply", { ...params, body: { plan_hash } })),
    onSuccess: (data) => qc.setQueryData(key, data),
    onSettled: () => void qc.invalidateQueries({ queryKey: key }),
  });
  const p = plan.data;
  if (plan.isPending) return null;
  if (!p)
    return (
      <ErrorState
        title="Could not load the delay profile"
        error={plan.error}
        onRetry={() => void plan.refetch()}
      />
    );
  const stale = apply.error instanceof ApiError && apply.error.code === "plan_changed";

  return (
    <section aria-label="Delay for the wanted language" className={s.stack}>
      <h2 className={cx(ui.cardTitle, ui.flush)}>Delay for the wanted language</h2>
      {p.blocked === "no_language_score" ? (
        <p className={ui.hint}>
          No custom format scores a wanted language yet, so a delay would hold those releases too.
          Set up the language formats above first.
        </p>
      ) : (
        <p className={ui.hint}>
          {/* Only what is in the *arr is stated as fact: off or not applied yet, nothing waits. */}
          {p.mode === "off"
            ? "The delay is off. Switched on, the *arr would wait"
            : p.in_sync
              ? "The *arr waits"
              : "Once applied, the *arr waits"}{" "}
          {formatDuration(p.minutes * 60)} before grabbing a release for these tags; one that scores
          at least {p.bypass_score == null ? NO_VALUE : formatCount(p.bypass_score)} for the
          language goes at once.{" "}
          {p.mode === "off" && (
            <Link to={`/instances/${inst.id}?tab=settings`}>Turn on in Settings</Link>
          )}
        </p>
      )}
      {p.tags.length > 0 && (
        <ul className={cx(ui.hint, s.tagList)} aria-label="Assignment tags">
          {p.tags.map((t) => (
            <li key={t.label}>
              {t.label} ({t.target}):{" "}
              {t.covered ? (
                <Chip tone="ok">Covered</Chip>
              ) : (
                // The row that needs a look is marked like the ones that do not.
                <>
                  <Chip tone="warn">Not covered</Chip> {t.why_not}
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      {p.default_uncovered && (
        <p className={ui.hint}>
          Items without an assignment tag want another language too. Their delay is the default
          profile&apos;s; “Also change the default delay profile” in Settings covers them.
        </p>
      )}
      {!p.in_sync && p.changes.length > 0 && (
        <ul className={ui.hint} aria-label="Planned delay changes">
          {p.changes.map((c) => (
            <li key={c}>{c}</li>
          ))}
        </ul>
      )}
      {p.left.length > 0 && (
        <p className={ui.hint}>
          Changed by someone else since, left as they are: {p.left.join(", ")}
        </p>
      )}
      {p.mode === "propose" && !p.in_sync && (
        <div className={ui.actions}>
          <Confirm
            trigger={<Button variant="primary">Apply the delay</Button>}
            title="Change the *arr's delay profiles?"
            description="predatarr writes exactly the changes listed. Remove takes them back later."
            confirmLabel="Apply"
            confirmVariant="primary"
            onConfirm={() => apply.mutateAsync(p.plan_hash)}
          />
        </div>
      )}
      {/* An automatic write runs after a sync with nobody watching: this is where it shows. */}
      {p.last_error && (
        <Alert tone="danger" icon="✕">
          <strong>The last change failed</strong>
          <span>{arrErrorText(p.last_error)}</span>
        </Alert>
      )}
      {p.last_applied_at != null && (
        <p className={ui.hint}>
          Last changed in the *arr <RelTime at={p.last_applied_at} />.
        </p>
      )}
      {/* The dialog shows the failure; a stale plan also needs the reload explained here. */}
      {stale && (
        <p className={ui.errorText} role="alert">
          The *arr or the settings changed meanwhile. Check the new plan, then apply again.
        </p>
      )}
      {(p.mode !== "off" || p.managed) && (
        <div className={ui.actions}>
          <Confirm
            trigger={<Button variant="danger">Remove predatarr&apos;s delay</Button>}
            title="Remove predatarr's delay profile?"
            description="Deletes its delay profile and puts back the default profile's fields it changed, unless someone changed them since."
            confirmLabel="Remove"
            onConfirm={async () => {
              const data = await unwrap(api.POST("/api/v1/instances/{id}/delay/remove", params));
              qc.setQueryData(key, data);
            }}
          />
        </div>
      )}
    </section>
  );
}
