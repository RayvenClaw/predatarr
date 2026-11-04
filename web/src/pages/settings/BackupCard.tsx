import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { api, ApiError, baseUrl, unwrap, type Schemas } from "../../api/client";
import {
  Alert,
  Button,
  buttonClass,
  Card,
  Confirm,
  cx,
  ErrorText,
  Field,
  ui,
} from "../../components/ui";
import { formatBytes, formatCount } from "../../lib/format";
import { AUDIT } from "./queries";
import s from "./Settings.module.css";

type Backup = "config" | "database";
type Config = Schemas["ConfigBackup"];
type Report = Schemas["RestoreReport"];

/** The largest restore the server takes (its RESTORE_MAX_BYTES). */
const RESTORE_MAX_BYTES = 4 * 1024 * 1024;
/** The cap as the rest of the app writes sizes ("4.0 MB"). */
const RESTORE_MAX = formatBytes(RESTORE_MAX_BYTES);

/** Every SQLite database file starts with these bytes. */
const SQLITE_MAGIC = "SQLite format 3\0";

/** How long a download's object URL outlives its click: some browsers read it only afterwards. */
const REVOKE_AFTER_MS = 30_000;

/** What a predatarr configuration export says it is. The server checks everything else. */
function isConfigBackup(v: unknown): v is Config {
  return (
    typeof v === "object" &&
    v !== null &&
    "format" in v &&
    v.format === "predatarr-config" &&
    "version" in v &&
    v.version === 1
  );
}

async function isBackup(what: Backup, blob: Blob): Promise<boolean> {
  if (what === "database") {
    return (await blob.slice(0, SQLITE_MAGIC.length).text()) === SQLITE_MAGIC;
  }
  try {
    return isConfigBackup(JSON.parse(await blob.text()));
  } catch {
    return false;
  }
}

/**
 * A backup as the server sent it. Not through `api`, which parses JSON: the snapshot is a binary
 * file, and the export is kept byte for byte. An answer that is not a backup (a reverse proxy's
 * sign-in page, say) is refused rather than saved as one.
 */
async function fetchBackup(what: Backup): Promise<Blob> {
  const blob = await unwrap(
    (async () => {
      const response = await globalThis.fetch(
        new Request(`${baseUrl()}/api/v1/backup/${what}`, { credentials: "same-origin" }),
      );
      if (response.ok) return { data: await response.blob(), response };
      return { error: (await response.json().catch(() => undefined)) as unknown, response };
    })(),
  );
  if (!(await isBackup(what, blob))) {
    throw new ApiError(
      502,
      "not_a_backup",
      "The answer was not a predatarr backup. If a reverse proxy signs you in, reload the page and retry.",
    );
  }
  return blob;
}

/** Today in local time as YYYY-MM-DD, for file names that sort. */
function today() {
  const d = new Date();
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

/** Hand `blob` to the browser's downloads as `name`, through a short-lived object URL. */
function saveFile(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.hidden = true;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), REVOKE_AFTER_MS);
}

/** A picked restore file, or why it is not one. Read only once its size is known to be sane. */
async function readBackup(file: File): Promise<{ doc: Config } | { error: string }> {
  if (file.size > RESTORE_MAX_BYTES) {
    return { error: `The file is over ${RESTORE_MAX}, more than a configuration backup can be.` };
  }
  let doc: unknown;
  try {
    doc = JSON.parse(await file.text());
  } catch {
    return { error: "The file is not JSON. Choose a configuration backup downloaded above." };
  }
  if (!isConfigBackup(doc)) {
    return { error: "This is not a predatarr configuration backup this version can read." };
  }
  return { doc };
}

/**
 * What a restore writes, or wrote, and what it leaves out. `aliases` is how many title aliases
 * the file holds: a dry run cannot tell how many will find their title.
 */
function RestoreSummary({ report, aliases = 0 }: { report: Report; aliases?: number }) {
  const r = report;
  const done: [string, string][] = [];
  const left: [string, string][] = [];
  const named = (into: [string, string][], label: string, names: string[], then = "") => {
    if (names.length === 0) return;
    into.push([`${label} (${formatCount(names.length)})`, names.join(", ") + then]);
  };
  const counted = (into: [string, string][], label: string, n: number, then = "") => {
    if (n > 0) into.push([label, formatCount(n) + then]);
  };
  named(done, "New targets", r.targets_created);
  named(done, "Replaced targets", r.targets_updated);
  named(done, "Instances given their saved settings and tag assignments", r.instances_restored);
  named(done, "Indexers given their saved settings and links", r.indexers_restored);
  named(done, "New instances, with the API key you gave", r.instances_created);
  named(done, "New indexers, with the API key you gave", r.indexers_created);
  named(done, "Usenet providers given their saved settings", r.usenet_providers_restored);
  named(done, "New Usenet providers, with the password you gave", r.usenet_providers_created);
  named(done, "Notification channels given their saved events", r.notify_channels_restored);
  named(done, "Download clients given their saved category", r.download_clients_restored ?? []);
  named(
    done,
    "Settings replaced by the saved ones",
    r.settings_restored.map((k) => SETTING_LABEL[k] ?? k),
  );
  if (r.discovery_settings_restored) {
    done.push(["Discovery settings", "replaced by the saved ones"]);
  }
  if (r.dry_run) {
    counted(
      done,
      "Title aliases and blocks",
      aliases - r.title_aliases_skipped,
      ", if their titles are in the library",
    );
  } else {
    counted(done, "Title aliases and blocks put back", r.title_aliases_restored);
  }
  const addThem = "; add them with their API key, then restore again";
  const needed = new Set(r.secrets_needed.map((n) => n.name.toLowerCase()));
  const unasked = (names: string[]) => names.filter((n) => !needed.has(n.toLowerCase()));
  named(left, "Instances not set up here", unasked(r.instances_skipped), addThem);
  named(left, "Indexers not set up here", unasked(r.indexers_skipped), addThem);
  named(
    left,
    "Notification channels not set up here",
    r.notify_channels_skipped,
    "; their address is not in the file, add them in Settings → Connections",
  );
  named(
    left,
    "Download clients not set up here",
    r.download_clients_skipped ?? [],
    "; their address and key are not in the file, add them in Settings → Connections",
  );
  counted(left, "Indexer links to instances not set up here", r.links_skipped);
  named(
    left,
    "Index sync stays off for",
    r.indexer_sync_left_off,
    "; switch it on there when ready",
  );
  named(left, "Subtitles set to report, as Bazarr is not connected", r.bazarr_not_connected);
  counted(left, "Discovery rules, which a restore leaves alone", r.discovery_rules_ignored);
  // A dry run looks up no title: what it leaves out are the aliases of missing instances.
  if (r.dry_run) {
    counted(
      left,
      "Title aliases and blocks for instances not set up here",
      r.title_aliases_skipped,
      addThem,
    );
  } else {
    counted(
      left,
      "Title aliases and blocks not put back (instance not set up here, or title not in the library)",
      r.title_aliases_skipped,
      "; add or sync the instance, then restore again",
    );
  }
  const list = (rows: [string, string][]) => (
    <dl className={s.report}>
      {rows.map(([label, text]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd>{text}</dd>
        </div>
      ))}
    </dl>
  );
  return (
    <>
      {done.length > 0 ? list(done) : <p>Nothing in this file applies here.</p>}
      {left.length > 0 && (
        <Alert tone="warn" icon="⚠">
          <strong>Left out</strong>
          {list(left)}
        </Alert>
      )}
    </>
  );
}

const SETTING_LABEL: Record<string, string> = {
  retention: "data retention (older records go at the next cleanup)",
  snapshot_schedule: "scheduled snapshots",
  stream_settings: "stream settings",
};

const SECRET_LABEL: Record<string, string> = {
  instance: "API key of instance",
  indexer: "API key of indexer",
  usenet_provider: "Password of Usenet provider",
};

type Needed = Schemas["NeededSecret"];
const secretKey = (n: Needed) => `${n.kind}:${n.name}`;

/** The keys and passwords typed for what the file has and this predatarr lacks, as the API takes them. */
function secretsOf(needed: Needed[], typed: Record<string, string>) {
  const pick = (kind: string) =>
    Object.fromEntries(
      needed
        .filter((n) => n.kind === kind && typed[secretKey(n)]?.trim())
        .map((n) => [n.name, typed[secretKey(n)] ?? ""]),
    );
  return {
    instance_keys: pick("instance"),
    indexer_keys: pick("indexer"),
    usenet_passwords: pick("usenet_provider"),
  };
}

/** Restore a configuration backup: pick a file, see what it writes, then apply it. */
function RestoreSection() {
  const qc = useQueryClient();
  const doneRef = useRef<HTMLHeadingElement>(null);
  const nameId = useId();
  /** Counts picks, so a slow read of an earlier file never wins over a later one. */
  const picks = useRef(0);
  const [fileName, setFileName] = useState("");
  const [fileError, setFileError] = useState<string>();
  const [restored, setRestored] = useState<{ name: string; report: Report }>();
  const [typed, setTyped] = useState<Record<string, string>>({});
  const preview = useMutation({
    mutationFn: (doc: Config) =>
      unwrap(
        api.POST("/api/v1/backup/config", { params: { query: { dry_run: true } }, body: doc }),
      ),
  });
  const plan = preview.data;

  // The confirmation's opener (Apply) is gone with the plan, so its result takes focus. The
  // confirmation has closed by then (it closes as the restore resolves) and leaves focus there.
  useEffect(() => {
    if (restored) doneRef.current?.focus();
  }, [restored]);

  async function pick(file: File | undefined) {
    const pickNo = ++picks.current;
    preview.reset();
    setRestored(undefined);
    setFileError(undefined);
    setTyped({});
    setFileName(file?.name ?? "");
    if (!file) return;
    const read = await readBackup(file);
    if (pickNo !== picks.current) return;
    if ("error" in read) setFileError(read.error);
    else preview.mutate(read.doc);
  }

  async function apply() {
    // Exactly what the preview was made from.
    const doc = preview.variables;
    if (!doc) return;
    const needed = preview.data?.secrets_needed ?? [];
    const body = needed.length > 0 ? { ...doc, secrets: secretsOf(needed, typed) } : doc;
    const report = await unwrap(api.POST("/api/v1/backup/config", { body }));
    setTyped({});
    setRestored({ name: fileName, report });
    setFileName("");
    preview.reset();
    // Targets, instances, indexers, aliases and discovery settings may all have changed.
    void qc.invalidateQueries();
  }

  return (
    <div className={s.restore}>
      <div>
        <h3 className={s.subTitle}>Restore a configuration</h3>
        <p className={ui.hint}>
          Targets are created or, under the same name, replaced. Instances and indexers already set
          up here, matched by name, get their saved settings. Nothing is deleted, and no URL, API
          key, password or session changes.
        </p>
      </div>
      <Field
        label="Configuration backup"
        hint={`A .json file downloaded above, up to ${RESTORE_MAX}. You see what it writes before anything is applied.`}
        error={fileError}
      >
        {(p) => (
          // The native control is emptied after each pick, so it would say "No file chosen" beside
          // the plan for the file it read. It stays, hidden, for focus and the keyboard; the label
          // is what shows, with the picked file's name after it.
          <div className={s.filePick}>
            <input
              {...p}
              aria-describedby={cx(fileName && nameId, p["aria-describedby"]) || undefined}
              className={cx("visually-hidden", s.fileInput)}
              type="file"
              accept="application/json,.json"
              onChange={(e) => {
                const file = e.target.files?.[0];
                // Emptied at once: a browser fires no change for the file the picker already
                // holds, and that file, fixed on disk, must be pickable again.
                e.target.value = "";
                void pick(file);
              }}
            />
            <label htmlFor={p.id} className={cx(buttonClass(), s.fileButton)}>
              Choose file…
            </label>
            {fileName && (
              <span id={nameId} className={s.fileName}>
                {fileName}
              </span>
            )}
          </div>
        )}
      </Field>
      <p className={ui.hint} role="status">
        {preview.isPending
          ? "Checking what it writes…"
          : plan
            ? "Nothing has changed yet. Below is all that applying it writes, including what is already the same here."
            : restored
              ? "Restored. See what it wrote below."
              : ""}
      </p>
      <ErrorText error={preview.error} />
      {plan && (
        <section className={s.plan} aria-labelledby="restore-plan-title">
          <h4 id="restore-plan-title">What applying “{fileName}” writes</h4>
          <RestoreSummary report={plan} aliases={preview.variables?.title_aliases?.length} />
          {plan.secrets_needed.length > 0 && (
            <fieldset className={ui.fieldset}>
              <legend>Create what is missing here</legend>
              <p className={ui.hint}>
                The file holds no key or password. Give one to create that instance, indexer or
                provider with its saved settings; leave it empty to skip it. They are sent once,
                with this restore, and stored encrypted like any other.
              </p>
              {plan.secrets_needed.map((n) => (
                <Field key={secretKey(n)} label={`${SECRET_LABEL[n.kind] ?? n.kind} “${n.name}”`}>
                  {(p) => (
                    <input
                      {...p}
                      className={ui.input}
                      type="password"
                      autoComplete="off"
                      spellCheck={false}
                      value={typed[secretKey(n)] ?? ""}
                      onChange={(e) => setTyped((t) => ({ ...t, [secretKey(n)]: e.target.value }))}
                    />
                  )}
                </Field>
              ))}
            </fieldset>
          )}
          <div>
            <Confirm
              trigger={<Button variant="primary">Apply this backup</Button>}
              title="Apply this backup?"
              description="The targets, settings and links listed are replaced by the saved ones. Nothing is deleted, and no URL, API key, password or session changes."
              confirmLabel="Apply backup"
              onConfirm={apply}
            />
          </div>
        </section>
      )}
      {restored && (
        <section className={s.plan} aria-labelledby="restore-done-title">
          <h4 id="restore-done-title" ref={doneRef} tabIndex={-1}>
            Restored “{restored.name}”
          </h4>
          <RestoreSummary report={restored.report} />
        </section>
      )}
    </div>
  );
}

export function BackupCard() {
  const qc = useQueryClient();
  const download = useMutation({
    mutationFn: async (what: Backup) =>
      saveFile(
        await fetchBackup(what),
        what === "config" ? `predatarr-config-${today()}.json` : `predatarr-${today()}.db`,
      ),
    // The server records a snapshot download.
    onSuccess: (_, what) => {
      if (what === "database") void qc.invalidateQueries({ queryKey: AUDIT });
    },
  });
  const button = (what: Backup, label: string) => (
    <Button
      busy={download.isPending && download.variables === what}
      disabled={download.isPending}
      onClick={() => download.mutate(what)}
    >
      {label}
    </Button>
  );
  return (
    <Card aria-labelledby="backup-title">
      <h2 id="backup-title" className={ui.cardTitle}>
        Backup
      </h2>
      <div className={s.backups}>
        <div className={s.backup}>
          <div>
            <h3 className={s.subTitle}>Configuration</h3>
            <p className={ui.hint}>
              Targets, instance and indexer settings, tag assignments, title aliases and discovery
              settings. It holds no API key, password or session, so it is safe to keep in a
              repository.
            </p>
          </div>
          {button("config", "Download configuration")}
        </div>
        <div className={s.backup}>
          <div>
            <h3 className={s.subTitle}>Database snapshot</h3>
            <p className={ui.hint}>
              Everything predatarr stores except sessions, API and AI keys and caches. The *arr and
              indexer API keys and Usenet passwords in it are encrypted with the secret key file:
              back that file up as well, a restore needs both.
            </p>
          </div>
          {button("database", "Download database snapshot")}
        </div>
        <ErrorText error={download.error} />
        <RestoreSection />
      </div>
    </Card>
  );
}
