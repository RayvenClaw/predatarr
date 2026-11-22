import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { keys } from "../../api/queries";
import { api, ApiError, unwrap } from "../../api/client";
import { Button, Confirm, ErrorText, ui } from "../../components/ui";

const LABEL: Record<string, string> = {
  preferAndUpgrade: "Prefer and Upgrade",
  doNotUpgrade: "Do not Upgrade",
  doNotPrefer: "Do not Prefer",
};

/**
 * "Fix this in the *arr" for the `propers_preferred` and `file_revision` warnings: one write of
 * Media Management's "Propers and Repacks", after showing it before and after, with an undo. While
 * it prefers them, the *arr refuses every first release over a PROPER or REPACK file, whatever
 * its language, so the other language never gets in.
 */
export function PropersFix({ instanceId, name }: { instanceId: number; name: string }) {
  const qc = useQueryClient();
  const params = { params: { path: { id: instanceId } } };
  const key = ["propers", instanceId];
  const state = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/instances/{id}/propers", { ...params, signal })),
    retry: false,
  });
  const done = () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: keys.preflight(instanceId) });
  };
  const undo = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/instances/{id}/propers/undo", params)),
    onSettled: done,
  });
  const d = state.data;
  if (!d) return state.isError ? <ErrorText error={state.error} /> : null;
  const now = d.current ?? "";
  return (
    <div className={ui.actions}>
      {d.proposed && (
        <Confirm
          trigger={<Button>Fix this in {name}</Button>}
          title={`Change ${name}'s Media Management?`}
          confirmVariant="primary"
          confirmLabel="Apply"
          description={
            <>
              <span>
                Propers and Repacks: {LABEL[now] ?? now} → {LABEL[d.proposed] ?? d.proposed}
              </span>
              <br />
              <span>Nothing else changes. The undo button puts it back.</span>
            </>
          }
          onConfirm={async () => {
            try {
              await unwrap(
                api.POST("/api/v1/instances/{id}/propers/fix", {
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
          title={`Undo the fix in ${name}?`}
          confirmVariant="primary"
          confirmLabel="Undo the fix"
          description="Propers and Repacks goes back to what it was, unless someone changed it since."
          onConfirm={() => undo.mutateAsync()}
        />
      )}
      {undo.data?.left && <span className={ui.hint}>Left as it is: someone changed it since.</span>}
      <ErrorText
        error={state.error instanceof ApiError && state.error.status === 404 ? null : state.error}
      />
    </div>
  );
}
