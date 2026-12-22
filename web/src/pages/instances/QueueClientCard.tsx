import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../../api/client";
import type { Instance } from "../../api/queries";
import {
  Button,
  Card,
  Chip,
  ErrorText,
  Field,
  Loading,
  RelTime,
  Select,
  ui,
} from "../../components/ui";
import { formatBytes } from "../../lib/format";
import s from "./Instances.module.css";

const DOWNLOAD_CLIENTS = ["download-clients"] as const;

/** Which saved download client's queue predatarr reads for this instance, and what it says. */
export function QueueClientCard({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const key = ["instances", inst.id, "queue-client"];
  const state = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/instances/{id}/queue-client", {
          params: { path: { id: inst.id } },
          signal,
        }),
      ),
  });
  const clients = useQuery({
    queryKey: DOWNLOAD_CLIENTS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/download-clients", { signal })),
  });
  const link = useMutation({
    mutationFn: (client_id: number | null) =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/queue-client", {
          params: { path: { id: inst.id } },
          body: { client_id },
        }),
      ),
    onSuccess: (data) => qc.setQueryData(key, data),
  });
  const d = state.data;
  const suggested = clients.data?.find((c) => c.id === d?.suggested_client_id);
  return (
    <Card aria-labelledby={`queue-client-${inst.id}`}>
      <h2 id={`queue-client-${inst.id}`} className={ui.cardTitle}>
        Download client queue
      </h2>
      <div className={s.stack}>
        <p className={ui.hint}>
          predatarr reads the queue of a saved SABnzbd or NZBGet, never changes it, and holds
          searches back while it is paused or out of space.
        </p>
        {state.isPending && <Loading />}
        <ErrorText error={state.error ?? link.error} />
        {d && (
          <>
            <Field label="Client">
              {(p) => (
                <Select
                  {...p}
                  value={d.client_id ?? ""}
                  disabled={link.isPending}
                  onChange={(e) => link.mutate(e.target.value ? Number(e.target.value) : null)}
                >
                  <option value="">None</option>
                  {clients.data?.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            {suggested && (
              <div className={ui.actions}>
                <Button
                  size="sm"
                  className={ui.buttonWrap}
                  busy={link.isPending}
                  onClick={() => link.mutate(suggested.id)}
                >
                  Use {suggested.name}, the *arr&apos;s download client
                </Button>
              </div>
            )}
            {d.client_id != null && d.error && (
              <div>
                <Chip tone="danger" icon="!" wrap>
                  Could not be read ({d.error})
                </Chip>
              </div>
            )}
            {d.client_id != null && !d.error && d.read_at != null && (
              <p>
                {d.held === "paused" && "Paused. "}
                {d.held === "disk_full" && "Out of disk space. "}
                {d.items ?? 0} in its queue, {formatBytes(d.left_bytes ?? 0)} left,{" "}
                {formatBytes(d.speed_bps ?? 0)}/s
                {d.free_bytes != null ? `, ${formatBytes(d.free_bytes)} free` : ""}. Read{" "}
                <RelTime at={d.read_at} />.
              </p>
            )}
          </>
        )}
      </div>
    </Card>
  );
}
