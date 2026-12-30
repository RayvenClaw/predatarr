import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { keys, type Instance } from "../../api/queries";
import { Alert, Button, ErrorText, Loading, Modal, ui } from "../../components/ui";
import { appName } from "../../lib/apps";

type Report = Schemas["DetachReport"];

const PART: Record<string, string> = {
  indexers: "Indexer entries",
  webhook: "Webhook",
  formats: "Language formats",
  delay: "Delay profile",
  extra_files: "Extra-file settings",
  propers: "Propers and Repacks",
};

function Parts({ report }: { report: Report }) {
  return (
    <ul className={ui.list} aria-label="What predatarr wrote">
      {report.parts.map((p) => (
        <li key={p.part}>
          <strong>{PART[p.part] ?? p.part}:</strong>{" "}
          {p.error
            ? `could not be read (${p.error})`
            : p.items.length === 0
              ? "nothing of predatarr's"
              : p.items.join(", ")}
        </li>
      ))}
    </ul>
  );
}

/** Take back what predatarr wrote into the *arr, after showing what that is. */
export function DetachButton({ inst }: { inst: Instance }) {
  const [open, setOpen] = useState(false);
  const qc = useQueryClient();
  const app = appName(inst.kind);
  const preview = useQuery({
    queryKey: [...keys.instances, inst.id, "detach"],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/detach", { params: { path: { id: inst.id } }, signal }),
      ),
    enabled: open,
    gcTime: 0,
  });
  const run = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/instances/{id}/detach", { params: { path: { id: inst.id } } })),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.instances }),
  });
  const close = () => {
    setOpen(false);
    run.reset();
  };
  const done = run.data;
  return (
    <>
      <Button size="sm" variant="danger" onClick={() => setOpen(true)}>
        Detach from {app}
      </Button>
      {open && (
        <Modal
          open
          onOpenChange={close}
          busy={run.isPending}
          title={`Detach “${inst.name}” from ${app}?`}
          footer={
            <>
              <Button disabled={run.isPending} onClick={close}>
                {done ? "Close" : "Cancel"}
              </Button>
              {!done && (
                <Button
                  variant="danger"
                  busy={run.isPending}
                  disabled={!preview.data}
                  onClick={() => run.mutate()}
                >
                  Detach
                </Button>
              )}
            </>
          }
        >
          {done ? (
            <>
              <Alert tone={done.parts.some((p) => p.error) ? "warn" : "ok"} icon="✓">
                <span>Done. The instance is paused; resume it to use it again, or delete it.</span>
              </Alert>
              <Parts report={done} />
            </>
          ) : (
            <>
              <p className={ui.hint}>
                This takes back what predatarr wrote into {app}, and only that: its indexer entries,
                webhook, language formats, delay profile and extra-file settings. Then the instance
                is paused. Do this before you delete it.
              </p>
              {preview.isPending && <Loading />}
              <ErrorText error={preview.error} />
              {preview.data && <Parts report={preview.data} />}
              <ErrorText error={run.error} />
            </>
          )}
        </Modal>
      )}
    </>
  );
}
