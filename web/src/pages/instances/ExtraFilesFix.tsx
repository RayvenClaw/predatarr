import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { keys } from "../../api/queries";
import { api, ApiError, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import { Alert, Button, Confirm, ErrorState, ErrorText, ui } from "../../components/ui";

/**
 * "Fix this in Radarr" for the `extras_not_imported` warning (docs/specs/arr-extra-files.md):
 * one write of the two media-management fields, after showing them before and after. With a
 * `note` it stands alone, as on the Bazarr card: it says what is wrong itself, and stays quiet when
 * Radarr cannot answer (the instance's own status says so).
 */
export function ExtraFilesFix({ inst, note }: { inst: Instance; note?: string }) {
  const qc = useQueryClient();
  const params = { params: { path: { id: inst.id } } };
  const key = ["extra-files", inst.id];
  const state = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/instances/{id}/extra-files", { ...params, signal })),
    enabled: inst.kind === "radarr",
    retry: false,
  });
  const done = () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: keys.preflight(inst.id) });
  };
  const undo = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/instances/{id}/extra-files/undo", params)),
    onSettled: done,
  });
  const d = state.data;
  if (state.isError && !d && note) return null;
  if (state.isError && !d)
    return <ErrorState stale error={state.error} onRetry={() => void state.refetch()} />;
  if (!d?.applies) return null;
  const now = d.current;
  const to = d.proposed;
  const actions = (
    <div className={ui.actions}>
      {to && (
        <Confirm
          trigger={<Button variant="primary">Fix this in Radarr</Button>}
          title="Change Radarr's Media Management?"
          confirmVariant="primary"
          confirmLabel="Apply"
          description={
            <>
              <span>
                Import Extra Files: {now.import_extra_files ? "on" : "off"} →{" "}
                {to.import_extra_files ? "on" : "off"}
              </span>
              <br />
              <span>
                Extra File Extensions: “{now.extra_file_extensions}” → “{to.extra_file_extensions}”
              </span>
              <br />
              <span>Nothing else changes.</span>
            </>
          }
          onConfirm={async () => {
            try {
              await unwrap(
                api.POST("/api/v1/instances/{id}/extra-files/fix", {
                  ...params,
                  body: { expected: now },
                }),
              );
            } finally {
              done();
            }
          }}
        />
      )}
      {d.changed_at != null && (
        <Confirm
          trigger={<Button busy={undo.isPending}>Undo the fix</Button>}
          title="Undo the fix in Radarr?"
          confirmVariant="primary"
          confirmLabel="Undo the fix"
          description="Import Extra Files and Extra File Extensions go back to what they were, unless someone changed them since."
          onConfirm={() => undo.mutateAsync()}
        />
      )}
      {undo.data && undo.data.left.length > 0 && (
        <span className={ui.hint}>Left as changed since: {undo.data.left.join(", ")}</span>
      )}
      <ErrorText
        error={state.error instanceof ApiError && state.error.status === 404 ? null : state.error}
      />
    </div>
  );
  if (!note || !to) return actions;
  return (
    <>
      <Alert tone="warn">{note}</Alert>
      {actions}
    </>
  );
}
