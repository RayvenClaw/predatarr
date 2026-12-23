import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Link } from "react-router";
import { api, ApiError, errorMessage, unwrap } from "../../api/client";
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
  RelTime,
  RequestId,
  Select,
  Skeleton,
  Skeletons,
  ui,
  cx,
  Table,
} from "../../components/ui";
import { formatCount, SYNC_ERROR_LABEL } from "../../lib/format";
import { useLeaveGuard } from "../../lib/hooks";
import {
  indexerKeys,
  SYNC_ERROR,
  SYNC_LEVELS,
  useIndexers,
  useProxyKeyStatus,
  useSyncSettings,
  wholeError,
  type SyncPreview,
  type SyncResult,
  type SyncSettings,
} from "./queries";
import s from "./Indexers.module.css";
import { HELP } from "../../app/help";

type Level = SyncSettings["level"];

function syncMessage(e: unknown): string | null {
  if (!(e instanceof ApiError)) return null;
  return SYNC_ERROR[e.code] ?? SYNC_ERROR_LABEL[e.code] ?? e.message;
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
  /**
   * Any change: "Saved" no longer describes the form. `unsaved` says whether the form now
   * differs from the saved settings, which are what a preview or a sync uses.
   */
  onEdit: (unsaved: boolean) => void;
}) {
  const qc = useQueryClient();
  const [form, setForm] = useState({
    level: current.level,
    url: current.proxy_url ?? "",
    hours: String(current.drift_check_hours),
    purge: current.purge_before_hunt,
  });
  const { level, url, hours, purge } = form;
  const change = (patch: Partial<typeof form>) => {
    const next = { ...form, ...patch };
    setForm(next);
    onEdit(
      next.level !== current.level ||
        next.url.trim() !== (current.proxy_url ?? "") ||
        Number(next.hours) !== current.drift_check_hours ||
        next.purge !== current.purge_before_hunt,
    );
  };
  const setLevel = (v: Level) => change({ level: v });
  const setUrl = (v: string) => change({ url: v });
  const setHours = (v: string) => change({ hours: v });
  const setPurge = (v: boolean) => change({ purge: v });
  const [touched, setTouched] = useState(false);
  const hoursN = Number(hours);
  const urlError =
    level !== "off" && !/^https?:\/\/[^\s/?#]+/i.test(url.trim())
      ? "Enter the address, for example http://predatarr:9797."
      : undefined;
  const hoursError = wholeError(hours, 1, 168);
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
    onSuccess: (data) => {
      // The answer is the saved settings: Preview and Sync now follow them at once.
      qc.setQueryData(indexerKeys.sync(inst.id), data);
      // Saving queues a sync, which makes a key if there is none. It runs a few seconds later, so
      // this reload usually comes too early: at Add and remove or Full the key's state asks again
      // until a key exists (useProxyKeyStatus), and creating a key checks again first (ProxyKey).
      void qc.invalidateQueries({ queryKey: indexerKeys.proxyKey(inst.id) });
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
      <div className={cx(s.two, s.long)}>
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
              autoCapitalize="none"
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
      <div className={ui.actions}>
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
          Nothing to change. {formatCount(preview.in_sync)}{" "}
          {preview.in_sync === 1 ? "entry is" : "entries are"} as wanted.
        </p>
      ) : (
        <div className={ui.tableWrap}>
          <Table aria-label="Planned changes">
            <thead>
              <tr>
                <th scope="col">Change</th>
                <th scope="col">Entry</th>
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
          </Table>
        </div>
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

/** Entry outcomes that are not the *arr's own words. */
const ENTRY_NOTE: Record<string, string> = {
  kept_until_replaced:
    "Kept until the shared entry is saved, so the instance does not lose its indexers meanwhile.",
  arr_schema_missing: "The instance offers no Newznab or Torznab indexer type.",
  arr_entry_missing: "The entry is gone from the instance.",
};

/** What a stored sync failure means. Anything else is the *arr's own words, and stays. */
function syncFailure(error: string): string {
  return ENTRY_NOTE[error] ?? SYNC_ERROR[error] ?? SYNC_ERROR_LABEL[error] ?? error;
}

function Result({ result }: { result: SyncResult }) {
  const failed = result.entries.filter((e) => !e.ok);
  return (
    <div className={s.stack} role="status">
      <p>
        Added {formatCount(result.created)}, updated {formatCount(result.updated)}, removed{" "}
        {formatCount(result.deleted)}
        {result.failed > 0 ? `, ${formatCount(result.failed)} failed` : ""}.
      </p>
      {failed.map((e) => (
        <Alert key={`${e.action}-${e.name}`} tone="danger" icon="✕">
          <strong>{e.name}</strong>
          <span>{e.error && syncFailure(e.error)}</span>
        </Alert>
      ))}
    </div>
  );
}

/**
 * What happens to the instance's copy of a rotated key at a sync level. Only Full updates
 * existing entries (src/indexers/sync.rs plan); Add and remove and Off never push a new key.
 * `undefined`: the settings have not loaded, or failed to, so no level is claimed.
 */
function rotation(level: Level | undefined, name: string) {
  if (level === undefined) {
    return {
      before: `The old key stops working at once. Unless index sync is Full, enter the new key in ${name} by hand, or its predatarr entries stop working.`,
      after: `Unless index sync is Full, enter this key in ${name}'s predatarr entries by hand now.`,
    };
  }
  if (level === "full") {
    return {
      before: `The old key stops working at once. The next sync, in a few seconds, puts the new one into ${name}.`,
      after:
        "The next sync puts it into the instance. Copy it only if you set the entry up by hand.",
    };
  }
  const why =
    level === "off"
      ? "Index sync is off"
      : "Index sync does not update existing entries at this level";
  return {
    before: `The old key stops working at once. ${why}, so enter the new key in ${name} by hand, or its predatarr entries stop working.`,
    after: `${why}: enter this key in ${name}'s predatarr entries by hand now.`,
  };
}

/**
 * The same for a first key, which the rotate call creates: no old key stops working. A sync at
 * Add and remove or Full puts it into the entries it makes; at Off none runs.
 */
function creation(level: Level | undefined, name: string) {
  if (level === undefined) {
    return {
      before: `The key is shown once. Unless index sync is on, enter it in ${name}'s predatarr entries by hand.`,
      after: `Unless index sync is on, enter this key in ${name}'s predatarr entries by hand now.`,
    };
  }
  if (level === "off") {
    return {
      before: `The key is shown once. Index sync is off, so enter it in ${name}'s predatarr entries by hand.`,
      after: `Index sync is off: enter this key in ${name}'s predatarr entries by hand now.`,
    };
  }
  return {
    before: `The key is shown once. The next sync, in a few seconds, puts it into ${name}.`,
    after: "The next sync puts it into the instance. Copy it only if you set the entry up by hand.",
  };
}

function ProxyKey({ inst, level }: { inst: Instance; level: Level | undefined }) {
  const qc = useQueryClient();
  // At Off no sync runs to make the key; while the level is unknown, none is promised.
  const syncMakesKey = level === "add_remove" || level === "full";
  // Until that sync has made it, the state is asked again: "No key yet" must not outlast it.
  const status = useProxyKeyStatus(inst.id, { syncMakesKey });
  // Only once the server says there is none: while it loads or failed to answer, one may exist.
  const first = status.data?.configured === false;
  // Whether the open dialog creates the first key, recorded as it opens. The poll above can find
  // the key a sync made while the dialog is open; following it would turn "Create a key?" into
  // "Rotate the key?" under the pointer and skip the check below, so one click meant to create
  // would replace the key the sync just put into the instance. The check reports that key and
  // only then the dialog switches to rotating.
  const [creating, setCreating] = useState(false);
  const text = creating ? creation(level, inst.name) : rotation(level, inst.name);
  const verb = first ? "Create key" : "Rotate key";
  const confirmVerb = creating ? "Create key" : "Rotate key";
  const none = syncMakesKey
    ? "No key yet. The next sync creates one."
    : "No key yet. Create one below.";
  const rotate = useMutation({
    // The answer keeps whether it made the first key: its note must not follow the status, which
    // says a key exists as soon as it reloads. Making it, the server only creates: a key that
    // exists by then answers 409 key_exists instead of being replaced.
    mutationFn: async (made: boolean) => ({
      made,
      ...(await unwrap(
        api.POST("/api/v1/instances/{id}/proxy-key/rotate", {
          params: { path: { id: inst.id } },
          body: { create_only: made },
        }),
      )),
    }),
    // The answer holds the key in plain text, as a new API key's does: the cache forgets it a
    // second after the page lets go. Not 0: TanStack re-checks a running mutation nobody watches
    // every gcTime.
    gcTime: 1_000,
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.proxyKey(inst.id) }),
  });
  return (
    <div className={s.stack}>
      {/* "No key yet" only when the server says so, not while it loads or failed to answer. */}
      {!status.data ? (
        status.isError ? (
          <ErrorState
            title="Could not load the key's state"
            error={status.error}
            onRetry={() => void status.refetch()}
          />
        ) : (
          <Skeletons label="Loading the key's state…">
            <Skeleton width="60%" />
          </Skeletons>
        )
      ) : (
        <p className={ui.hint}>
          {status.data.configured ? (
            <>
              Key created <RelTime at={status.data.rotated_at} />
              {status.data.last_used_at ? (
                <>
                  , last used <RelTime at={status.data.last_used_at} />
                </>
              ) : (
                ", not used yet"
              )}
              .
            </>
          ) : (
            none
          )}
        </p>
      )}
      {rotate.data && (
        <Alert tone="info" icon="i" role="status">
          <strong>New key (shown once)</strong>
          <span className={s.keyBox}>{rotate.data.proxy_key}</span>
          <span>
            {(rotate.data.made ? creation(level, inst.name) : rotation(level, inst.name)).after}
          </span>
        </Alert>
      )}
      <div className={ui.actions}>
        <Confirm
          trigger={
            <Button
              aria-label={first ? `Create key for ${inst.name}` : `Rotate key of ${inst.name}`}
            >
              {verb}
            </Button>
          }
          title={creating ? "Create a key?" : "Rotate the key?"}
          description={text.before}
          confirmLabel={confirmVerb}
          // A first key replaces nothing.
          confirmVariant={creating ? "primary" : "danger"}
          onOpen={() => setCreating(first)}
          onConfirm={async () => {
            if (!creating) return rotate.mutateAsync(false);
            // Any sync makes the key when there is none, also one this page does not see (the one
            // a save queues, one after an indexer changed, the drift check). Ask again, so no key
            // is replaced without the warning: the dialog stays open and now gives it.
            const meanwhile = () => {
              setCreating(false);
              return new ApiError(
                409,
                "key_exists",
                "A key was made meanwhile, so this now rotates it. Check the warning, then confirm again.",
              );
            };
            const now = await status.refetch({ throwOnError: true });
            if (now.data?.configured) throw meanwhile();
            try {
              return await rotate.mutateAsync(true);
            } catch (e) {
              // A sync made it after that check: the server kept that key, and says so the same way.
              if (e instanceof ApiError && e.status === 409 && e.code === "key_exists") {
                void qc.invalidateQueries({ queryKey: indexerKeys.proxyKey(inst.id) });
                throw meanwhile();
              }
              throw e;
            }
          }}
        />
      </div>
    </div>
  );
}

function InstanceSync({
  inst,
  onUnsaved,
}: {
  inst: Instance;
  /** Whether this card's settings form differs from the saved settings. */
  onUnsaved: (id: number, unsaved: boolean) => void;
}) {
  const qc = useQueryClient();
  const settings = useSyncSettings(inst.id);
  const indexers = useIndexers();
  const [preview, setPreview] = useState<SyncPreview | null>(null);
  const [result, setResult] = useState<SyncResult | null>(null);
  const [needsConfirm, setNeedsConfirm] = useState(false);
  const [saved, setSaved] = useState(false);

  // What a preview or a sync answers reaches the screen through per-call callbacks: TanStack drops
  // those once reset() (saving the settings) or a newer call replaces the request, so an answer
  // about old settings or an older request never shows. The hook-level ones would still run.
  const plan = useMutation({
    mutationFn: () =>
      unwrap(
        api.GET("/api/v1/instances/{id}/indexer-sync/preview", {
          params: { path: { id: inst.id } },
        }),
      ),
  });
  const showPlan = () => {
    // Until this request answers, no plan is on screen to be taken for its answer, or confirmed.
    setPreview(null);
    plan.mutate(undefined, {
      onSuccess: (p) => {
        setPreview(p);
        setResult(null);
      },
    });
  };
  const run = useMutation({
    mutationFn: (confirm: boolean) =>
      unwrap(
        api.POST("/api/v1/instances/{id}/indexer-sync", {
          params: { path: { id: inst.id } },
          body: { confirm_deletes: confirm },
        }),
      ),
    // The sync ran even when the page no longer shows its answer: the entries changed.
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: indexerKeys.all });
      void qc.invalidateQueries({ queryKey: indexerKeys.sync(inst.id) });
    },
    // Past the level check, a sync makes the key if there is none before the *arr is asked or a
    // confirmation is (ensure_proxy_key in src/indexers/syncer.rs), so also after an error.
    onSettled: () => void qc.invalidateQueries({ queryKey: indexerKeys.proxyKey(inst.id) }),
  });
  const answered = {
    onSuccess: (r: SyncResult) => {
      setResult(r);
      setPreview(null);
      setNeedsConfirm(false);
    },
    onError: (e: unknown) => {
      const needs = e instanceof ApiError && e.code === "sync_confirm_required";
      setNeedsConfirm(needs);
      // Confirming is only offered next to the deletions it confirms.
      if (needs) showPlan();
    },
  };

  // The settings form starts over whenever the saved settings change.
  const formKey = settings.data
    ? `${settings.data.level}|${settings.data.proxy_url}|${settings.data.drift_check_hours}|${settings.data.purge_before_hunt}`
    : "";
  // Preview and sync use the saved settings, so they wait while the form differs from them.
  const [unsavedIn, setUnsavedIn] = useState<string | null>(null);
  const unsaved = unsavedIn === formKey;
  useEffect(() => {
    onUnsaved(inst.id, unsaved);
    return () => onUnsaved(inst.id, false);
  }, [inst.id, unsaved, onUnsaved]);

  const linked = (indexers.data ?? []).flatMap((ix) =>
    ix.links.filter((l) => l.instance_id === inst.id).map((l) => ({ ix, l })),
  );
  const off = settings.data?.level === "off";

  return (
    <Card aria-label={`Index sync for ${inst.name}`}>
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>
          <Link to={`/instances/${inst.id}`}>{inst.name}</Link>{" "}
          <Chip tone="outline">{inst.kind === "radarr" ? "Radarr" : "Sonarr"}</Chip>
        </h2>
        {settings.isPending && <Loading />}
        {settings.isError && (
          <ErrorState
            stale={!!settings.data}
            error={settings.error}
            onRetry={() => void settings.refetch()}
          />
        )}
        {settings.data && (
          <>
            <Settings
              key={formKey}
              inst={inst}
              current={settings.data}
              saved={saved}
              onSaved={() => {
                setSaved(true);
                setUnsavedIn(null);
                // A plan, a result, an error or a confirmation belonged to the old settings.
                setPreview(null);
                setResult(null);
                setNeedsConfirm(false);
                plan.reset();
                run.reset();
              }}
              onEdit={(changed) => {
                setSaved(false);
                setUnsavedIn(changed ? formKey : null);
              }}
            />
            <div className={cx(ui.actions, s.section)}>
              <Button
                disabled={unsaved}
                busy={plan.isPending}
                onClick={showPlan}
                aria-label={`Preview changes for ${inst.name}`}
              >
                Preview changes
              </Button>
              <Button
                disabled={unsaved || off}
                busy={run.isPending}
                onClick={() => run.mutate(false, answered)}
                aria-label={`Sync now for ${inst.name}`}
              >
                Sync now
              </Button>
              {unsaved ? (
                <span className={ui.hint}>
                  Save the settings first: preview and sync use the saved ones.
                </span>
              ) : (
                off && <span className={ui.hint}>Choose a level other than Off to sync.</span>
              )}
            </div>
            <ErrorText error={plan.error} />
            {run.error && !needsConfirm && (
              <Alert tone="danger" icon="✕" role="alert">
                <span>{syncMessage(run.error) ?? errorMessage(run.error)}</span>
                <RequestId error={run.error} />
              </Alert>
            )}
            {needsConfirm && (
              <Alert tone="warn" icon="!" role="alert">
                <strong>{SYNC_ERROR.sync_confirm_required}</strong>
                <span>
                  Check the planned changes, and confirm only if removing them is what you want.
                </span>
              </Alert>
            )}
            {needsConfirm && plan.isPending && <Loading label="Loading the planned changes…" />}
            {preview && <Plan preview={preview} />}
            {/* Only next to the plan the latest preview answered, never an older one. */}
            {needsConfirm && plan.isSuccess && preview && (
              <div className={ui.actions}>
                <Confirm
                  trigger={
                    <Button variant="danger" disabled={unsaved} busy={run.isPending}>
                      Remove these entries
                    </Button>
                  }
                  title={`Remove these entries from ${inst.name}?`}
                  description="The planned changes above are made in the instance. predatarr can add the entries again, but not any edits made to them there."
                  confirmLabel="Confirm and remove"
                  onConfirm={() => run.mutateAsync(true, answered)}
                />
              </div>
            )}
            {result && <Result result={result} />}
            {settings.data.last_run_at && !result && (
              <p className={ui.hint}>
                Last sync <RelTime at={settings.data.last_run_at} />.
              </p>
            )}
          </>
        )}
        <h3 className={cx(ui.eyebrow, s.section)}>Linked indexers</h3>
        <p className={ui.hint}>
          {inst.name} gets one shared entry per protocol, and predatarr asks every linked indexer
          behind it, so each search is one request from {inst.name}.
        </p>
        {!indexers.data ? (
          indexers.isError ? (
            <ErrorState error={indexers.error} onRetry={() => void indexers.refetch()} />
          ) : (
            <Skeletons label="Loading the linked indexers…">
              <Skeleton height="2rem" />
            </Skeletons>
          )
        ) : linked.length === 0 ? (
          <p className={ui.hint}>
            No indexer is linked to {inst.name}. Link one on the{" "}
            <Link to="/indexers">Indexers page</Link>.
          </p>
        ) : (
          <div className={ui.tableWrap}>
            <Table aria-label={`Indexers linked to ${inst.name}`}>
              <thead>
                <tr>
                  <th scope="col">Indexer</th>
                  <th scope="col">In the instance</th>
                  <th scope="col">Last sync</th>
                </tr>
              </thead>
              <tbody>
                {linked.map(({ ix, l }) => (
                  <tr key={ix.id}>
                    <td>{ix.name}</td>
                    <td>
                      {!l.enabled
                        ? "Off"
                        : l.arr_indexer_id
                          ? `Entry #${l.arr_indexer_id}`
                          : "Not added yet"}
                    </td>
                    <td>
                      {l.last_sync_error ? (
                        <span role="status">{syncFailure(l.last_sync_error)}</span>
                      ) : (
                        <RelTime at={l.last_synced_at} empty="Never" />
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        )}
        <h3 className={cx(ui.eyebrow, s.section)}>predatarr's key for this instance</h3>
        <ProxyKey inst={inst} level={settings.data?.level} />
      </div>
    </Card>
  );
}

export function SyncPage() {
  const instances = useInstances();
  // One poller for every card: a background sync adds entries and sets their last sync.
  useIndexers({ poll: true });
  // One leave guard for every card, so leaving asks once however many forms are unsaved.
  const [unsaved, setUnsaved] = useState<ReadonlySet<number>>(new Set());
  const onUnsaved = useCallback(
    (id: number, u: boolean) =>
      setUnsaved((had) => {
        if (had.has(id) === u) return had;
        const next = new Set(had);
        if (u) next.add(id);
        else next.delete(id);
        return next;
      }),
    [],
  );
  useLeaveGuard(unsaved.size > 0);
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Index sync"
        help={HELP.sync}
        description="Puts the linked indexers into Radarr and Sonarr as entries that point at predatarr. predatarr only changes the entries it made."
      />
      {instances.isPending && <Loading />}
      {instances.isError && (
        <ErrorState
          stale={!!instances.data}
          error={instances.error}
          onRetry={() => void instances.refetch()}
        />
      )}
      {instances.data?.length === 0 && (
        <Card>
          <EmptyState title="No instances yet">Add a Radarr or Sonarr instance first.</EmptyState>
        </Card>
      )}
      <div className={s.stack}>
        {instances.data?.map((i) => (
          <InstanceSync key={i.id} inst={i} onUnsaved={onUnsaved} />
        ))}
      </div>
    </>
  );
}
