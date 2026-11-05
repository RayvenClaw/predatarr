/**
 * Several indexers at once (indexer-proxy spec §10.1): test them with their stored connection, and
 * enable, disable, link, edit or delete the chosen ones in one request.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import type { components } from "../../api/schema";
import { Button, Checkbox, Confirm, ErrorText, Field, Modal, ui } from "../../components/ui";
import { plural } from "../../lib/format";
import { INDEXER_ERROR, indexerKeys, wholeError, type Indexer } from "./queries";
import s from "./Indexers.module.css";

type BulkBody = components["schemas"]["IndexerBulk"];
type BulkResult = components["schemas"]["IndexerBulkResult"];

/** A test's outcome on a row: running, passed, or the reason it failed. */
export type TestState = { state: "running" } | { state: "ok" } | { state: "failed"; text: string };

/** Test one indexer with what is stored for it (key, proxy), as its own form's Test does. */
export async function testStored(ix: Indexer): Promise<TestState> {
  try {
    const r = await unwrap(
      api.POST("/api/v1/indexers/test", {
        body: {
          base_url: ix.base_url,
          api_path: ix.api_path,
          allow_http: ix.allow_http,
          timeout_s: ix.timeout_s,
          indexer_id: ix.id,
        },
      }),
    );
    if (r.ok) return { state: "ok" };
    return {
      state: "failed",
      text: (r.code && INDEXER_ERROR[r.code]) || r.message || "The test failed.",
    };
  } catch {
    return { state: "failed", text: "The test could not run." };
  }
}

/** Run `each` over `items`, `width` at a time, in order. */
export async function inTurns<T>(items: T[], width: number, each: (t: T) => Promise<void>) {
  let next = 0;
  const lane = async () => {
    while (next < items.length) {
      const item = items[next++];
      if (item !== undefined) await each(item);
    }
  };
  await Promise.all(Array.from({ length: Math.min(width, items.length) }, lane));
}

export function TestResult({ result }: { result: TestState | undefined }) {
  if (!result) return null;
  if (result.state === "running") return <span className={ui.hint}>Testing…</span>;
  if (result.state === "ok") return <span className={ui.hint}>Test passed.</span>;
  return <span className={ui.fieldError}>Test failed: {result.text}</span>;
}

function useBulk(onDone: (r: BulkResult, body: BulkBody) => void) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: BulkBody) => unwrap(api.POST("/api/v1/indexers/bulk", { body })),
    onSuccess: (r, body) => {
      void qc.invalidateQueries({ queryKey: indexerKeys.all });
      onDone(r, body);
    },
  });
}

/** A number field's value: empty = `null`, else a whole number. */
const parsed = (v: string) => (v.trim() === "" ? null : Number(v));

/** The error of an optional whole-number field; empty keeps each indexer's own value. */
const optionalError = (v: string, min: number, max: number) =>
  v.trim() === "" ? undefined : wholeError(v, min, max);

/** What a bulk action did, for the line under the list once the choice is cleared. */
export function bulkText(r: BulkResult, body: BulkBody): string {
  if (body.action !== "link_all") return "";
  return r.links_added > 0
    ? `Made ${plural(r.links_added, "new link")}; the instances get them on the next sync.`
    : "Every chosen indexer was already linked to every instance.";
}

function EditModal({
  ids,
  open,
  onOpenChange,
  onDone,
}: {
  ids: number[];
  open: boolean;
  onOpenChange: (o: boolean) => void;
  onDone: (r: BulkResult, body: BulkBody) => void;
}) {
  const [priority, setPriority] = useState("");
  const [timeout, setTimeout] = useState("");
  const [interval, setIntervalMs] = useState("");
  const [concurrent, setConcurrent] = useState("");
  const [touched, setTouched] = useState(false);
  const [queries, setQueries] = useState("");
  const [grabs, setGrabs] = useState("");
  const [clearQueries, setClearQueries] = useState(false);
  const [clearGrabs, setClearGrabs] = useState(false);
  const bulk = useBulk((r, body) => {
    onDone(r, body);
    onOpenChange(false);
  });
  const errors = {
    priority: optionalError(priority, 1, 50),
    timeout: optionalError(timeout, 5, 25),
    interval: optionalError(interval, 0, 60_000),
    concurrent: optionalError(concurrent, 1, 10),
    queries: clearQueries ? undefined : optionalError(queries, 1, 1_000_000),
    grabs: clearGrabs ? undefined : optionalError(grabs, 1, 1_000_000),
  };
  const invalid = Object.values(errors).some(Boolean);
  const show = (m: string | undefined) => (touched ? m : undefined);
  const edit: NonNullable<BulkBody["edit"]> = {
    ...(parsed(priority) !== null ? { priority: parsed(priority) as number } : {}),
    ...(parsed(timeout) !== null ? { timeout_s: parsed(timeout) as number } : {}),
    ...(parsed(interval) !== null ? { min_interval_ms: parsed(interval) as number } : {}),
    ...(parsed(concurrent) !== null ? { max_concurrent: parsed(concurrent) as number } : {}),
    ...(clearQueries
      ? { queries_per_day: null }
      : parsed(queries) !== null
        ? { queries_per_day: parsed(queries) }
        : {}),
    ...(clearGrabs
      ? { grabs_per_day: null }
      : parsed(grabs) !== null
        ? { grabs_per_day: parsed(grabs) }
        : {}),
  };
  const empty = Object.keys(edit).length === 0;
  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (!empty && !invalid) bulk.mutate({ ids, action: "edit", edit });
  }
  const formId = "bulk-edit";
  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={`Edit ${plural(ids.length, "indexer")}`}
      description="Fields left empty stay as each indexer has them. The limits count in each indexer's own unit: per day, per hour or per rolling 24 hours, as set on it."
      dirty={!empty}
      busy={bulk.isPending}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)} disabled={bulk.isPending}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form={formId} disabled={empty || bulk.isPending}>
            Save
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <div className={s.limits}>
          <Field label="Priority (1–50)" error={show(errors.priority)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={priority}
                onChange={(e) => setPriority(e.target.value)}
              />
            )}
          </Field>
          <Field label="Timeout in seconds (5–25)" error={show(errors.timeout)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={timeout}
                onChange={(e) => setTimeout(e.target.value)}
              />
            )}
          </Field>
          <Field label="Minimum time between requests (ms)" error={show(errors.interval)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={interval}
                onChange={(e) => setIntervalMs(e.target.value)}
              />
            )}
          </Field>
          <Field label="Requests at once (1–10)" error={show(errors.concurrent)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={concurrent}
                onChange={(e) => setConcurrent(e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Search limit"
            hint="In each indexer's own unit."
            error={show(errors.queries)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                disabled={clearQueries}
                value={queries}
                onChange={(e) => setQueries(e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Download limit"
            hint="In each indexer's own unit."
            error={show(errors.grabs)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                disabled={clearGrabs}
                value={grabs}
                onChange={(e) => setGrabs(e.target.value)}
              />
            )}
          </Field>
        </div>
        <Checkbox label="No search limit" checked={clearQueries} onChange={setClearQueries} />
        <Checkbox label="No download limit" checked={clearGrabs} onChange={setClearGrabs} />
        <ErrorText error={bulk.error} />
      </form>
    </Modal>
  );
}

/** The actions for the chosen indexers, shown while any is chosen. */
export function BulkBar({
  chosen,
  onDone,
}: {
  chosen: Indexer[];
  onDone: (r: BulkResult, body: BulkBody) => void;
}) {
  const [editing, setEditing] = useState(false);
  const bulk = useBulk(onDone);
  const ids = chosen.map((i) => i.id);
  // A failure shows below the buttons; the delete dialog awaits its own.
  const run = (action: BulkBody["action"]) => bulk.mutate({ ids, action });
  return (
    <div className={s.bulk} role="group" aria-label="Chosen indexers">
      <span className={ui.hint}>{plural(ids.length, "indexer")} chosen</span>
      <Button disabled={bulk.isPending} onClick={() => run("enable")}>
        Enable
      </Button>
      <Button disabled={bulk.isPending} onClick={() => run("disable")}>
        Disable
      </Button>
      <Button disabled={bulk.isPending} onClick={() => run("link_all")}>
        Link to all instances
      </Button>
      <Button disabled={bulk.isPending} onClick={() => setEditing(true)}>
        Edit
      </Button>
      <Confirm
        trigger={<Button variant="danger">Delete chosen</Button>}
        title={`Delete ${plural(ids.length, "indexer")}?`}
        description="Their cached answers and links are removed; the instances' shared entries follow on the next sync."
        confirmLabel="Delete indexers"
        onConfirm={() => bulk.mutateAsync({ ids, action: "delete" })}
      />
      <ErrorText error={bulk.error} />
      {editing && <EditModal ids={ids} open onOpenChange={setEditing} onDone={onDone} />}
    </div>
  );
}
