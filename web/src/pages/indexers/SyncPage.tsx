import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, ApiError, NO_BODY, unwrap } from "../../api/client";
import { useInstances, type Instance } from "../../api/queries";
import {
  Alert,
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
  PageHeader,
  Select,
  ui,
  cx,
} from "../../components/ui";
import { formatRelative } from "../../lib/format";
import {
  indexerKeys,
  SYNC_ERROR,
  SYNC_LEVELS,
  useIndexers,
  useProxyKeyStatus,
  useSyncSettings,
  type SyncPreview,
  type SyncResult,
  type SyncSettings,
} from "./queries";
import s from "./Indexers.module.css";

type Level = SyncSettings["level"];

function syncMessage(e: unknown): string | null {
  if (!(e instanceof ApiError)) return null;
  return SYNC_ERROR[e.code] ?? e.message;
}

function Settings({
  inst,
  current,
  saved,
  onSaved,
  onEdit,
}: {
  inst: Instance;
  current: SyncSettings;
  saved: boolean;
  onSaved: () => void;
  /** Any change after a save: "Saved" no longer describes the form. */
  onEdit: () => void;
}) {
  const qc = useQueryClient();
  const [level, setLevelRaw] = useState<Level>(current.level);
  const [url, setUrlRaw] = useState(current.proxy_url ?? "");
  const [hours, setHoursRaw] = useState(String(current.drift_check_hours));
  const [purge, setPurgeRaw] = useState(current.purge_before_hunt);
  const edited =
    <T,>(set: (v: T) => void) =>
    (v: T) => {
      onEdit();
      set(v);
    };
  const setLevel = edited(setLevelRaw);
  const setUrl = edited(setUrlRaw);
  const setHours = edited(setHoursRaw);
  const setPurge = edited(setPurgeRaw);
  const [touched, setTouched] = useState(false);
  const hoursN = Number(hours);
  const urlError =
    level !== "off" && !/^https?:\/\/[^\s/?#]+/i.test(url.trim())
      ? "Enter the address, for example http://predatarr:9797."
      : undefined;
  const hoursError = !(hoursN >= 1 && hoursN <= 168) ? "1–168 hours." : undefined;
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/indexer-sync", {
          params: { path: { id: inst.id } },
          body: {
            level,
            drift_check_hours: hoursN,
            purge_before_hunt: purge,
            ...(url.trim() ? { proxy_url: url.trim() } : {}),
          },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: indexerKeys.sync(inst.id) });
      onSaved();
    },
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (!urlError && !hoursError) save.mutate();
  }
  const hint = SYNC_LEVELS.find((l) => l.value === level)?.hint;
  return (
    <form
      className={s.form}
      onSubmit={submit}
      noValidate
      aria-label={`Sync settings for ${inst.name}`}
    >
      <div className={s.two}>
        <Field label="Sync level" hint={hint}>
          {(p) => (
            <Select {...p} value={level} onChange={(e) => setLevel(e.target.value as Level)}>
              {SYNC_LEVELS.map((l) => (
                <option key={l.value} value={l.value}>
                  {l.label}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field
          label="Address of predatarr, as the instance sees it"
          hint="The instance connects to this address; it is where the indexer entries point."
          error={touched ? urlError : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              placeholder="http://predatarr:9797"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          )}
        </Field>
      </div>
      <div className={s.two}>
        <Field label="Check for changes every (hours)" error={touched ? hoursError : undefined}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="number"
              min={1}
              max={168}
              value={hours}
              onChange={(e) => setHours(e.target.value)}
            />
          )}
        </Field>
        <Checkbox
          label="Clear cached searches before a hunt"
          hint="So a hunt asks the indexers instead of repeating an hour-old answer."
          checked={purge}
          onChange={setPurge}
        />
      </div>
      {url.trim().startsWith("http:") && (
        <Alert tone="info" icon="i">
          <span>
            Plain HTTP works on predatarr's port for private networks only, and only for the indexer
            proxy.
          </span>
        </Alert>
      )}
      <ErrorText error={save.error} />
      <div className={s.actions}>
        <Button type="submit" variant="primary" busy={save.isPending}>
          Save settings
        </Button>
        {saved && (
          <Chip tone="ok" icon="✓">
            Saved
          </Chip>
        )}
      </div>
    </form>
  );
}

function Plan({ preview }: { preview: SyncPreview }) {
  return (
    <div className={s.stack}>
      {preview.actions.length === 0 ? (
        <p>
          Nothing to change. {preview.in_sync} {preview.in_sync === 1 ? "entry is" : "entries are"}{" "}
          as wanted.
        </p>
      ) : (
        <table className={ui.table} aria-label="Planned changes">
          <thead>
            <tr>
              <th>Change</th>
              <th>Entry</th>
            </tr>
          </thead>
          <tbody>
            {preview.actions.map((a) => (
              <tr key={`${a.action}-${a.name}-${a.arr_id ?? "new"}`}>
                <td>
                  {a.action === "create" ? "Add" : a.action === "update" ? "Update" : "Remove"}
                </td>
                <td>{a.name}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {preview.level === "off" && (
        <p className={ui.hint}>The level is off: this shows what Full would do.</p>
      )}
      {preview.unmanaged.length > 0 && (
        <p className={ui.hint}>
          Not made by predatarr, so never touched: {preview.unmanaged.join(", ")}.
        </p>
      )}
    </div>
  );
}

function Result({ result }: { result: SyncResult }) {
  const failed = result.entries.filter((e) => !e.ok);
  return (
    <div className={s.stack} role="status">
      <p>
        Added {result.created}, updated {result.updated}, removed {result.deleted}
        {result.failed > 0 ? `, ${result.failed} failed` : ""}.
      </p>
      {failed.map((e) => (
        <Alert key={`${e.action}-${e.name}`} tone="danger" icon="✕">
          <strong>{e.name}</strong>
          <span>{e.error}</span>
        </Alert>
      ))}
    </div>
  );
}

function ProxyKey({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const status = useProxyKeyStatus(inst.id);
  const rotate = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/proxy-key/rotate", {
          params: { path: { id: inst.id } },
          ...NO_BODY,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.proxyKey(inst.id) }),
  });
  return (
    <div className={s.stack}>
      <p>
        {status.data?.configured
          ? `Key created ${formatRelative(status.data.rotated_at)}${status.data.last_used_at ? `, last used ${formatRelative(status.data.last_used_at)}` : ", not used yet"}.`
          : "No key yet. Sync creates one."}
      </p>
      {rotate.data && (
        <Alert tone="info" icon="i" role="status">
          <strong>New key (shown once)</strong>
          <span className={s.keyBox}>{rotate.data.proxy_key}</span>
          <span>
            With index sync on, the instance already has it. Copy it only if you set the indexer up
            by hand.
          </span>
        </Alert>
      )}
      <div className={s.actions}>
        <Confirm
          trigger={<Button aria-label={`Rotate the key of ${inst.name}`}>Rotate key</Button>}
          title="Rotate the key?"
          description={`The old key stops working at once. ${inst.name} gets the new one on the next sync.`}
          confirmLabel="Rotate key"
          onConfirm={() => rotate.mutateAsync()}
        />
      </div>
    </div>
  );
}

function InstanceSync({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const settings = useSyncSettings(inst.id);
  const indexers = useIndexers();
  const [preview, setPreview] = useState<SyncPreview | null>(null);
  const [result, setResult] = useState<SyncResult | null>(null);
  const [needsConfirm, setNeedsConfirm] = useState(false);
  const [saved, setSaved] = useState(false);

  const plan = useMutation({
    mutationFn: () =>
      unwrap(
        api.GET("/api/v1/instances/{id}/indexer-sync/preview", {
          params: { path: { id: inst.id } },
        }),
      ),
    onSuccess: (p) => {
      setPreview(p);
      setResult(null);
    },
  });
  const run = useMutation({
    mutationFn: (confirm: boolean) =>
      unwrap(
        api.POST("/api/v1/instances/{id}/indexer-sync", {
          params: { path: { id: inst.id } },
          body: { confirm_deletes: confirm },
        }),
      ),
    onSuccess: (r) => {
      setResult(r);
      setPreview(null);
      setNeedsConfirm(false);
      void qc.invalidateQueries({ queryKey: indexerKeys.all });
      void qc.invalidateQueries({ queryKey: indexerKeys.sync(inst.id) });
    },
    onError: (e) => setNeedsConfirm(e instanceof ApiError && e.code === "sync_confirm_required"),
  });

  const linked = (indexers.data ?? []).flatMap((ix) =>
    ix.links.filter((l) => l.instance_id === inst.id).map((l) => ({ ix, l })),
  );
  const off = settings.data?.level === "off";

  return (
    <Card aria-label={`Index sync for ${inst.name}`}>
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>
          {inst.name} <Chip tone="outline">{inst.kind}</Chip>
        </h2>
        {settings.isPending && <Loading />}
        {settings.isError && (
          <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
        )}
        {settings.data && (
          <>
            <Settings
              key={`${settings.data.level}|${settings.data.proxy_url}|${settings.data.drift_check_hours}|${settings.data.purge_before_hunt}`}
              inst={inst}
              current={settings.data}
              saved={saved}
              onSaved={() => setSaved(true)}
              onEdit={() => setSaved(false)}
            />
            <div className={cx(s.actions, s.section)}>
              <Button
                busy={plan.isPending}
                onClick={() => plan.mutate()}
                aria-label={`Preview the sync of ${inst.name}`}
              >
                Preview changes
              </Button>
              <Button
                variant="primary"
                disabled={off}
                busy={run.isPending}
                onClick={() => run.mutate(false)}
                aria-label={`Sync ${inst.name} now`}
              >
                Sync now
              </Button>
              {off && <span className={ui.hint}>Choose a level other than Off to sync.</span>}
            </div>
            <ErrorText error={plan.error} />
            {run.error && !needsConfirm && (
              <Alert tone="danger" icon="✕" role="alert">
                <span>{syncMessage(run.error)}</span>
              </Alert>
            )}
            {needsConfirm && (
              <Alert tone="warn" icon="!" role="alert">
                <strong>{SYNC_ERROR.sync_confirm_required}</strong>
                <span>
                  Preview the changes, and confirm only if removing them is what you want.
                </span>
                <Button variant="danger" busy={run.isPending} onClick={() => run.mutate(true)}>
                  Confirm and remove
                </Button>
              </Alert>
            )}
            {preview && <Plan preview={preview} />}
            {result && <Result result={result} />}
            {settings.data.last_run_at && !result && (
              <p className={ui.hint}>Last sync {formatRelative(settings.data.last_run_at)}.</p>
            )}
          </>
        )}
        <h3 className={cx(ui.eyebrow, s.section)}>Linked indexers</h3>
        {linked.length === 0 ? (
          <p className={ui.hint}>
            No indexer is linked to {inst.name}. Link one on the Indexers page.
          </p>
        ) : (
          <table className={ui.table} aria-label={`Indexers linked to ${inst.name}`}>
            <thead>
              <tr>
                <th>Indexer</th>
                <th>In the instance</th>
                <th>Last sync</th>
              </tr>
            </thead>
            <tbody>
              {linked.map(({ ix, l }) => (
                <tr key={ix.id}>
                  <td>{ix.name}</td>
                  <td>
                    {!l.enabled
                      ? "Switched off"
                      : l.arr_indexer_id
                        ? `Entry #${l.arr_indexer_id}`
                        : "Not added yet"}
                  </td>
                  <td>
                    {l.last_sync_error ? (
                      <span role="status">{l.last_sync_error}</span>
                    ) : l.last_synced_at ? (
                      formatRelative(l.last_synced_at)
                    ) : (
                      "Never"
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <h3 className={cx(ui.eyebrow, s.section)}>Key</h3>
        <ProxyKey inst={inst} />
      </div>
    </Card>
  );
}

export function SyncPage() {
  const instances = useInstances();
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Index sync"
        description="Puts the linked indexers into Radarr and Sonarr as entries that point at predatarr. predatarr only changes the entries it made."
      />
      {instances.isPending && <Loading />}
      {instances.isError && (
        <ErrorState error={instances.error} onRetry={() => void instances.refetch()} />
      )}
      {instances.data?.length === 0 && (
        <Card>
          <EmptyState title="No instances">Add a Radarr or Sonarr instance first.</EmptyState>
        </Card>
      )}
      <div className={s.stack}>
        {instances.data?.map((i) => (
          <InstanceSync key={i.id} inst={i} />
        ))}
      </div>
    </>
  );
}
