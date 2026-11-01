import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { keys } from "../../api/queries";
import { Link } from "react-router";
import { api, ApiError, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import {
  Alert,
  Button,
  Chip,
  Confirm,
  cx,
  ErrorState,
  Lang,
  RelTime,
  ui,
  Table,
} from "../../components/ui";
import { arrErrorText, formatCount, NO_VALUE } from "../../lib/format";
import s from "./Instances.module.css";

/** "0 → 1000", or just the value when it does not change. */
function change(before: unknown, after: unknown) {
  const b = before ?? NO_VALUE;
  const a = after ?? NO_VALUE;
  return b === a ? String(b) : `${String(b)} → ${String(a)}`;
}

/**
 * What predatarr would change in the *arr's profiles so the languages the targets want are
 * grabbed and imported (docs/specs/arr-language-formats.md §8).
 */
export function FormatsPanel({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const params = { params: { path: { id: inst.id } } };
  const key = ["formats", inst.id];
  const plan = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/instances/{id}/formats", { ...params, signal })),
    retry: false,
  });
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: keys.preflight(inst.id) });
    // The delay's bypass score comes from the formats.
    void qc.invalidateQueries({ queryKey: ["delay", inst.id] });
  };
  const apply = useMutation({
    mutationFn: (plan_hash: string) =>
      unwrap(api.POST("/api/v1/instances/{id}/formats/apply", { ...params, body: { plan_hash } })),
    onSuccess: (data) => qc.setQueryData(key, data),
    onSettled: refresh,
  });

  const p = plan.data;
  if (plan.isPending) return null;
  if (!p)
    return (
      <ErrorState
        title="Could not load the language formats"
        error={plan.error}
        onRetry={() => void plan.refetch()}
      />
    );
  const fixable = p.rows.filter((r) => r.fixable_after).length;
  const staleError = apply.error instanceof ApiError && apply.error.code === "plan_changed";

  return (
    <section aria-label="Language formats" className={s.stack}>
      <h2 className={cx(ui.cardTitle, ui.flush)}>Language formats</h2>
      {p.mode === "off" ? (
        <p className={ui.hint}>
          {p.in_sync || p.rows.length === 0 ? (
            "Language formats are off."
          ) : (
            <>
              predatarr can make {formatCount(fixable)} of these{" "}
              {fixable === 1 ? "profile and language" : "profiles and languages"} work by adding a
              language custom format to the *arr and scoring it.{" "}
            </>
          )}{" "}
          <Link to={`/instances/${inst.id}?tab=settings`}>Turn on in Settings</Link>
        </p>
      ) : p.mode === "auto" ? (
        <p className={ui.hint}>
          Applied automatically after every sync · last change <RelTime at={p.last_applied_at} />
        </p>
      ) : (
        <p className={ui.hint}>
          This changes how the *arr ranks every release in the profiles below. Nothing is written
          until you apply it.
        </p>
      )}
      {p.last_error && (
        <Alert tone="danger" icon="✕">
          <strong>The last change failed</strong>
          <span>{arrErrorText(p.last_error)}</span>
        </Alert>
      )}
      {p.rows.length > 0 && (
        <div className={ui.tableWrap}>
          <Table>
            <caption className="visually-hidden">Language formats: profile × language</caption>
            <thead>
              <tr>
                <th scope="col">Profile</th>
                <th scope="col">Language</th>
                <th scope="col">Items</th>
                <th scope="col">Score</th>
                <th scope="col">Cutoff score</th>
                <th scope="col">Upgrades</th>
                <th scope="col">Profile language</th>
                <th scope="col">Afterwards</th>
              </tr>
            </thead>
            <tbody>
              {p.rows.map((r) => (
                <tr key={`${r.profile_id}-${r.language}`}>
                  <th scope="row">{r.profile_name}</th>
                  <td>
                    <Lang code={r.language} /> {r.language_name}
                  </td>
                  <td>{formatCount(r.items)}</td>
                  <td>
                    {r.scored_by ? `by ${r.scored_by}` : change(r.score_before, r.score_after)}
                  </td>
                  <td>{change(r.cutoff_before, r.cutoff_after)}</td>
                  <td>
                    {change(
                      r.upgrade_allowed_before ? "on" : "off",
                      r.upgrade_allowed_after ? "on" : "off",
                    )}
                  </td>
                  <td>{change(r.language_before, r.language_after)}</td>
                  <td>
                    {r.fixable_after ? (
                      <Chip tone="ok" icon="✓">
                        Can be fixed
                      </Chip>
                    ) : (
                      <Chip tone="warn">Still blocked</Chip>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </Table>
        </div>
      )}
      {!p.in_sync && (
        <ul className={ui.hint} aria-label="Planned changes">
          {p.formats.map((f) => (
            <li key={`${f.action}-${f.name}`}>
              {f.action === "create" ? "Create" : "Delete"} the custom format {f.name}
            </li>
          ))}
          {p.profiles.map((pr) => (
            <li key={pr.profile_id}>
              Profile {pr.name}: {pr.changes.join("; ")}
            </li>
          ))}
        </ul>
      )}
      {p.left.length > 0 && (
        <p className={ui.hint}>
          Changed by someone else since, left as they are: {p.left.join(", ")}
        </p>
      )}
      {p.unmanaged.length > 0 && (
        <p className={ui.hint}>
          Not predatarr&apos;s, never touched: {p.unmanaged.join(", ")}. Rename them in the *arr if
          predatarr should make its own.
        </p>
      )}
      {p.skipped.map((reason) => (
        <p key={reason} className={ui.hint}>
          Skipped: {reason}
        </p>
      ))}
      {p.mode === "propose" && !p.in_sync && (
        <div className={ui.actions}>
          <Confirm
            trigger={<Button variant="primary">Apply the formats</Button>}
            title="Change the *arr's profiles?"
            description="predatarr writes exactly the changes listed. Remove takes them back later."
            confirmLabel="Apply"
            confirmVariant="primary"
            onConfirm={() => apply.mutateAsync(p.plan_hash)}
          />
        </div>
      )}
      {/* The dialog shows the failure; a stale plan also needs the reload explained here. */}
      {staleError && (
        <p className={ui.errorText} role="alert">
          The *arr or the settings changed meanwhile. Check the new plan above, then apply again.
        </p>
      )}
      {p.mode !== "off" || p.managed ? (
        <div className={ui.actions}>
          <Confirm
            trigger={<Button variant="danger">Remove predatarr&apos;s formats</Button>}
            title="Remove predatarr's language formats?"
            description="Deletes its custom formats and puts back each profile field it changed, unless someone changed it since."
            confirmLabel="Remove"
            onConfirm={async () => {
              const data = await unwrap(api.POST("/api/v1/instances/{id}/formats/remove", params));
              qc.setQueryData(key, data);
              refresh();
            }}
          />
        </div>
      ) : null}
    </section>
  );
}
