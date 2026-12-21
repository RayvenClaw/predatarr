/**
 * Keys for tools other than Radarr and Sonarr (cross-seed, autobrr, scripts), each with the
 * indexers it may use and its own limits (docs/specs/indexer-proxy.md §5.11).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, baseUrl, unwrap, type Schemas } from "../../api/client";
import {
  Button,
  Card,
  Checkbox,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  PageHeader,
  RelTime,
  ui,
} from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import { useIndexers } from "./queries";
import s from "./Indexers.module.css";

type Client = Schemas["ClientOut"];

const KEYS = ["indexers", "clients"] as const;

function useClients() {
  return useQuery({
    queryKey: KEYS,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/client-keys", { signal })),
  });
}

/** A whole number, or null for an empty or bad box. */
const whole = (v: string) => (/^\d{1,7}$/.test(v.trim()) ? Number(v) : null);

/** The ids of a key that still name an indexer, and how many name a deleted one. */
function liveIds(ids: number[], indexers: { id: number }[] | undefined) {
  if (!indexers) return { live: ids, deleted: 0 };
  const live = ids.filter((id) => indexers.some((ix) => ix.id === id));
  return { live, deleted: ids.length - live.length };
}

/** Category ids typed as `2000, 5000`; null when something else is in the box. */
function categoryIds(v: string): number[] | null {
  const parts = v
    .split(/[\s,]+/)
    .map((p) => p.trim())
    .filter(Boolean);
  const ids = parts.map((p) => (/^\d{1,6}$/.test(p) ? Number(p) : 0));
  return ids.every((n) => n >= 1) && ids.length <= 64 ? ids : null;
}

function ClientForm({
  client,
  onDone,
  onClose,
}: {
  client: Client | null;
  onDone: (created: { client: Client; key: string } | null) => void;
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const indexers = useIndexers();
  const [name, setName] = useState(client?.name ?? "");
  const [enabled, setEnabled] = useState(client?.enabled ?? true);
  const [chosen, setChosen] = useState<number[]>(client?.indexer_ids ?? []);
  // A deleted indexer stays on a key until it is saved; it cannot be ticked and the server
  // refuses it, so it is left out of the save.
  const kept = liveIds(chosen, indexers.data).live;
  const was = liveIds(client?.indexer_ids ?? [], indexers.data);
  const [cats, setCats] = useState((client?.categories ?? []).join(", "));
  const [seeders, setSeeders] = useState(String(client?.min_seeders ?? 0));
  const [perMinute, setPerMinute] = useState(String(client?.requests_per_minute ?? 60));
  const [grabs, setGrabs] = useState(
    client?.grabs_per_day != null ? String(client.grabs_per_day) : "",
  );
  const [queries, setQueries] = useState(
    client?.queries_per_day != null ? String(client.queries_per_day) : "",
  );
  const [touched, setTouched] = useState(false);
  const ids = categoryIds(cats);
  const sd = whole(seeders);
  const pm = whole(perMinute);
  const gp = grabs.trim() === "" ? undefined : whole(grabs);
  const qp = queries.trim() === "" ? undefined : whole(queries);
  const errors = {
    name: name.trim() === "" || name.trim().length > 64 ? "1–64 characters." : undefined,
    cats: ids ? undefined : "Category ids separated by commas, e.g. 2000, 5000.",
    seeders: sd !== null && sd <= 1000 ? undefined : "0–1000.",
    perMinute: pm !== null && pm >= 1 && pm <= 600 ? undefined : "1–600.",
    grabs:
      gp === undefined || (gp !== null && gp >= 1 && gp <= 1_000_000)
        ? undefined
        : "1–1,000,000, or empty.",
    queries:
      qp === undefined || (qp !== null && qp >= 1 && qp <= 1_000_000)
        ? undefined
        : "1–1,000,000, or empty.",
  };
  const bad = Object.values(errors).some(Boolean);
  const body = () => ({
    name: name.trim(),
    enabled,
    indexer_ids: kept,
    categories: ids ?? [],
    min_seeders: sd ?? 0,
    requests_per_minute: pm ?? 60,
    ...(typeof gp === "number" ? { grabs_per_day: gp } : {}),
    ...(typeof qp === "number" ? { queries_per_day: qp } : {}),
  });
  const save = useMutation({
    mutationFn: () =>
      client
        ? unwrap(
            api.PUT("/api/v1/client-keys/{id}", {
              params: { path: { id: client.id } },
              body: body(),
            }),
          ).then(() => null)
        : unwrap(api.POST("/api/v1/client-keys", { body: body() })),
    onSuccess: (created) => {
      void qc.invalidateQueries({ queryKey: KEYS });
      onDone(created);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTouched(true);
    if (!bad) save.mutate();
  };
  const formId = `client-form-${client?.id ?? "new"}`;
  const show = (m: string | undefined) => (touched ? m : undefined);
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={client ? `Edit ${client.name}` : "Add a client"}
      description="A tool that reads indexers through predatarr with its own key. It gets only the indexers and categories chosen here, and its own limits; the release filter and language titles do not apply to it."
      busy={save.isPending}
      footer={
        <>
          <Button onClick={onClose} disabled={save.isPending}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form={formId} busy={save.isPending}>
            {client ? "Save" : "Create key"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit}>
        <Field label="Name" error={show(errors.name)}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              maxLength={64}
              autoComplete="off"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Checkbox label="Use this client" checked={enabled} onChange={setEnabled} />
        <fieldset className={s.stack}>
          <legend className={ui.hint}>Indexers it may use (none ticked: all enabled ones)</legend>
          {was.deleted > 0 && (
            <p className={ui.hint}>
              {was.live.length === 0
                ? "Every indexer this key was limited to has been deleted, so it reaches no indexer now. Saving with none ticked opens all enabled indexers to it."
                : `${plural(was.deleted, "deleted indexer")} ${was.deleted === 1 ? "is" : "are"} no longer on this key; saving removes ${was.deleted === 1 ? "it" : "them"} from its list.`}
            </p>
          )}
          {(indexers.data ?? []).map((ix) => (
            <Checkbox
              key={ix.id}
              label={ix.name}
              checked={chosen.includes(ix.id)}
              onChange={(on) =>
                setChosen((c) => (on ? [...c, ix.id] : c.filter((x) => x !== ix.id)))
              }
            />
          ))}
        </fieldset>
        <Field label="Categories (empty: all)" error={show(errors.cats)}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              placeholder="2000, 5000"
              value={cats}
              onChange={(e) => setCats(e.target.value)}
            />
          )}
        </Field>
        <div className={s.limits}>
          <Field label="Minimum seeders (torrents)" error={show(errors.seeders)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={seeders}
                onChange={(e) => setSeeders(e.target.value)}
              />
            )}
          </Field>
          <Field label="Requests per minute" error={show(errors.perMinute)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={perMinute}
                onChange={(e) => setPerMinute(e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Searches per day"
            hint="Empty: no limit. Its searches never use the last fifth of an indexer's own daily limit, which stays for Radarr and Sonarr."
            error={show(errors.queries)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={queries}
                onChange={(e) => setQueries(e.target.value)}
              />
            )}
          </Field>
          <Field label="Downloads per day" hint="Empty: no limit." error={show(errors.grabs)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={grabs}
                onChange={(e) => setGrabs(e.target.value)}
              />
            )}
          </Field>
        </div>
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}

/** The key, shown once, with the address the tool needs. */
function KeyDialog({
  made,
  onClose,
}: {
  made: { client: Client; key: string };
  onClose: () => void;
}) {
  // Below <base href>: predatarr may serve under a base path, /torznab included.
  const origin = baseUrl();
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Key for ${made.client.name}`}
      description="Enter it as the API key in the tool. It is shown only now; rotate the key if it is lost."
      footer={
        <Button variant="primary" onClick={onClose}>
          Done
        </Button>
      }
    >
      <p>
        <code>{made.key}</code>
      </p>
      <p className={ui.hint}>
        Torznab/Newznab address of an indexer:{" "}
        <code>
          {origin}
          {made.client.path}/&lt;indexer id&gt;
        </code>{" "}
        (API path <code>/api</code>). The indexer ids are on the indexer list.
      </p>
    </Modal>
  );
}

function ClientRow({
  c,
  indexers,
  onEdit,
  onKey,
}: {
  c: Client;
  indexers: { id: number }[] | undefined;
  onEdit: () => void;
  onKey: (made: { client: Client; key: string }) => void;
}) {
  const qc = useQueryClient();
  const { live, deleted } = liveIds(c.indexer_ids, indexers);
  const reach = !c.indexer_ids.length
    ? "All indexers"
    : !live.length
      ? "No indexers: all deleted"
      : plural(live.length, "indexer") + (deleted ? ` (${deleted} deleted)` : "");
  const rotate = useMutation({
    mutationFn: () =>
      unwrap(api.POST("/api/v1/client-keys/{id}/rotate", { params: { path: { id: c.id } } })),
    onSuccess: (made) => {
      void qc.invalidateQueries({ queryKey: KEYS });
      onKey(made);
    },
  });
  const remove = useMutation({
    mutationFn: () =>
      unwrap(api.DELETE("/api/v1/client-keys/{id}", { params: { path: { id: c.id } } })),
    onSuccess: () => void qc.invalidateQueries({ queryKey: KEYS }),
  });
  return (
    <li>
      <Card>
        <div className={ui.row}>
          <div className={ui.rowMain}>
            <h2 className={ui.rowTitle}>{c.name}</h2>
            <span className={ui.rowMeta}>
              {!c.enabled && <Chip tone="neutral">Off</Chip>}
              <span className={ui.hint}>
                {reach}
                {c.categories.length ? ` · categories ${c.categories.join(", ")}` : ""}
              </span>
            </span>
            <span className={ui.hint}>
              {formatCount(c.requests_per_minute)} requests a minute
              {c.min_seeders > 0 ? ` · at least ${c.min_seeders} seeders` : ""}
              {" · "}
              {formatCount(c.grabs_today)}
              {c.grabs_per_day ? ` of ${formatCount(c.grabs_per_day)}` : ""} downloads today
              {" · "}
              {formatCount(c.queries_today)}
              {c.queries_per_day ? ` of ${formatCount(c.queries_per_day)}` : ""} searches today
            </span>
            <span className={ui.hint}>
              {c.last_used_at ? (
                <>
                  Last used <RelTime at={c.last_used_at} />
                </>
              ) : (
                "Never used"
              )}
            </span>
            <ErrorText error={rotate.error ?? remove.error} />
          </div>
          <div className={ui.actions}>
            <Button onClick={onEdit} aria-label={`Edit ${c.name}`}>
              Edit
            </Button>
            <Confirm
              trigger={<Button aria-label={`New key for ${c.name}`}>New key</Button>}
              title={`New key for ${c.name}?`}
              description="The old key stops working at once. The new one is shown once."
              confirmLabel="Make a new key"
              confirmVariant="primary"
              onConfirm={() => rotate.mutateAsync()}
            />
            <Confirm
              trigger={
                <Button variant="danger" aria-label={`Delete ${c.name}`}>
                  Delete
                </Button>
              }
              title={`Delete ${c.name}?`}
              description="Its key stops working at once. Its requests stay in the request log."
              confirmLabel="Delete client"
              onConfirm={() => remove.mutateAsync()}
            />
          </div>
        </div>
      </Card>
    </li>
  );
}

export function ClientsPage() {
  const list = useClients();
  const indexers = useIndexers();
  const [editing, setEditing] = useState<Client | "new" | null>(null);
  const [made, setMade] = useState<{ client: Client; key: string } | null>(null);
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Client keys"
        description="Keys for tools other than Radarr and Sonarr, such as cross-seed or autobrr. Each key opens only the indexers chosen for it, with its own limits."
        actions={
          <Button variant="primary" onClick={() => setEditing("new")}>
            <span aria-hidden="true">+</span> Add client
          </Button>
        }
      />
      {list.isPending && <Loading />}
      {list.isError && !list.data && (
        <ErrorState error={list.error} onRetry={() => void list.refetch()} />
      )}
      {list.data?.length === 0 && (
        <Card>
          <EmptyState title="No clients yet">
            Add one to give a tool its own key and address for your indexers.
          </EmptyState>
        </Card>
      )}
      {list.data && list.data.length > 0 && (
        <ul className={ui.list} aria-label="Client list">
          {list.data.map((c) => (
            <ClientRow
              key={c.id}
              c={c}
              indexers={indexers.data}
              onEdit={() => setEditing(c)}
              onKey={setMade}
            />
          ))}
        </ul>
      )}
      {editing && (
        <ClientForm
          key={editing === "new" ? "new" : editing.id}
          client={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
          onDone={(created) => {
            setEditing(null);
            if (created) setMade(created);
          }}
        />
      )}
      {made && <KeyDialog made={made} onClose={() => setMade(null)} />}
    </>
  );
}
