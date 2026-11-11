import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { api, ApiError, unwrap } from "../../api/client";
import { keys, type Instance } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Checkbox,
  Chip,
  Confirm,
  ErrorText,
  Field,
  Modal,
  RelTime,
  ui,
} from "../../components/ui";
import { WARNING_LABEL } from "../../lib/format";
import { ExtraFilesFix } from "./ExtraFilesFix";
import s from "./Instances.module.css";

const URL_MAX = 512;
const KEY_MAX = 128;

export const BAZARR_ERROR: Record<string, string> = {
  bazarr_unreachable: "Could not reach Bazarr.",
  bazarr_auth_failed: "Bazarr rejected the API key.",
  bazarr_redirected: "Bazarr answered with a redirect. Use the final URL.",
  bazarr_error: "Bazarr answered with an error.",
  bazarr_response_too_large: "Bazarr sent a response that is too large.",
  bazarr_invalid_response: "Bazarr sent a response predatarr does not understand.",
};

/** A refused test's text when Bazarr sent no message of its own. */
const bazarrTestText = (code: string | null | undefined) =>
  (code && BAZARR_ERROR[code]) ?? "The connection test failed.";

type Bazarr = Instance["bazarr"];

function BazarrForm({
  inst,
  open,
  onOpenChange,
}: {
  inst: Instance;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const qc = useQueryClient();
  const current = inst.bazarr;
  const initial = { url: current.base_url ?? "", key: "", http: current.allow_http };
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  // The server's own "enter the key" (the connection changed meanwhile, e.g. in another tab).
  const [serverKeyError, setServerKeyError] = useState<string | null>(null);
  const keyInput = useRef<HTMLInputElement>(null);
  const httpWarning = useId();
  const url = draft.url.trim();
  const key = draft.key.trim();
  let urlError: string | undefined;
  if (!/^https?:\/\/[^\s/?#]+/i.test(url))
    urlError = "Enter a URL starting with https:// (or http://).";
  else if (url.length > URL_MAX) urlError = `At most ${URL_MAX} characters.`;
  else if (/^http:/i.test(url) && !draft.http)
    urlError = "Plain HTTP needs “Allow plain HTTP” below.";
  let keyError: string | undefined;
  if (key.length > KEY_MAX) keyError = `At most ${KEY_MAX} characters.`;
  else if (!key && (!current.configured || url !== current.base_url)) {
    keyError = current.configured
      ? "Changing the URL needs the API key again."
      : "Enter the API key from Bazarr's Settings → General.";
  }
  const set = (patch: Partial<typeof draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    if (patch.url !== undefined || patch.key !== undefined) setServerKeyError(null);
    test.reset();
  };

  const test = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/bazarr/test", {
          params: { path: { id: inst.id } },
          body: { base_url: url, allow_http: draft.http, ...(key ? { api_key: key } : {}) },
        }),
      ),
  });
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/instances/{id}/bazarr", {
          params: { path: { id: inst.id } },
          body: { base_url: url, allow_http: draft.http, ...(key ? { api_key: key } : {}) },
        }),
      ),
    // Each save sets it afresh, so a repeated one counts as new (e.g. after ticking plain HTTP).
    onMutate: () => setServerKeyError(null),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.instances });
      setDraft((d) => ({ ...d, key: "" }));
    },
    onError: (e) => {
      if (e instanceof ApiError && e.code === "api_key_required") setServerKeyError(e.message);
    },
  });
  // Every such failed save takes focus to the key field, so a screen reader hears its error. Keyed
  // on the error object, as the message of a repeated failure is the same string.
  useEffect(() => {
    if (save.error instanceof ApiError && save.error.code === "api_key_required")
      keyInput.current?.focus();
  }, [save.error]);

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    // Per call: TanStack drops it once the form is reset or unmounted, so a save that lands after
    // the browser closed the dialog regardless does not close whatever is open by then.
    if (!urlError && !keyError) save.mutate(undefined, { onSuccess: () => onOpenChange(false) });
  }
  // Like Save, Test stays usable and a click on it marks what is wrong, instead of a disabled
  // button that cannot say why. A test needs both fields, so it marks them as Save does.
  function runTest() {
    if (urlError || keyError) setTouched(true);
    else test.mutate();
  }
  const formId = `bazarr-form-${inst.id}`;
  // A stray click beside the dialog must not throw away a typed URL and key.
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);

  const changeOpen = (o: boolean) => {
    if (!o) {
      setDraft(initial);
      setTouched(false);
      setServerKeyError(null);
      test.reset();
      save.reset();
    }
    onOpenChange(o);
  };

  return (
    <Modal
      open={open}
      onOpenChange={changeOpen}
      title={current.configured ? "Edit the Bazarr connection" : "Connect Bazarr"}
      dirty={dirty}
      busy={save.isPending}
      description={`Bazarr downloads the missing subtitle itself, so ${inst.name} does not have to fetch a whole new release.`}
      footer={
        <>
          <Button disabled={save.isPending} onClick={() => changeOpen(false)}>
            Cancel
          </Button>
          <Button busy={test.isPending} onClick={runTest}>
            Test connection
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            Save connection
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field
          label="Bazarr URL"
          hint="Include the URL base if Bazarr has one, e.g. https://bazarr.example.com/bazarr"
          error={touched ? urlError : undefined}
        >
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              maxLength={URL_MAX}
              placeholder="https://bazarr.example.com"
              value={draft.url}
              onChange={(e) => set({ url: e.target.value })}
            />
          )}
        </Field>
        <Field
          label="Bazarr API key"
          hint={
            current.api_key_set
              ? "A key is stored. Enter a new one to replace it. Changing the URL needs the key again."
              : "Settings → General → Security → API Key in Bazarr."
          }
          error={serverKeyError ?? (touched ? keyError : undefined)}
        >
          {(p) => (
            <input
              {...p}
              ref={keyInput}
              className={ui.input}
              name="bazarr_api_key"
              type="password"
              autoComplete="new-password"
              spellCheck={false}
              maxLength={KEY_MAX}
              value={draft.key}
              onChange={(e) => set({ key: e.target.value })}
            />
          )}
        </Field>
        <Checkbox
          label="Allow plain HTTP"
          checked={draft.http}
          onChange={(v) => set({ http: v })}
          describedBy={draft.http ? httpWarning : undefined}
        />
        {/* Always rendered, so ticking the box announces the warning (the reason the opt-in
            exists) to a screen reader, which otherwise hears only "checked". Coming back to
            the box, it is heard as the box's description. */}
        <div aria-live="polite" className={draft.http ? undefined : "visually-hidden"}>
          {draft.http && (
            <Alert tone="warn" icon="⚠">
              <span id={httpWarning}>
                Plain HTTP sends the API key unencrypted. Use it only for a Bazarr on the same host
                or the same Docker network.
              </span>
            </Alert>
          )}
        </div>
      </form>
      <div aria-live="polite" className={s.testResult}>
        {test.data?.ok && (
          <Chip tone="ok" icon="✓">
            Connected{test.data.version ? ` · Bazarr ${test.data.version}` : ""}
          </Chip>
        )}
        {test.data && !test.data.ok && (
          <Alert tone="danger" icon="✕">
            <strong>Connection failed</strong>
            <span>{test.data.message ?? bazarrTestText(test.data.code)}</span>
          </Alert>
        )}
        <ErrorText error={test.error} />
      </div>
      {!(save.error instanceof ApiError && save.error.code === "api_key_required") && (
        <ErrorText error={save.error} />
      )}
    </Modal>
  );
}

function Status({ bazarr }: { bazarr: Bazarr }) {
  if (bazarr.last_error) {
    return (
      <Chip tone="danger" icon="✕" wrap>
        {BAZARR_ERROR[bazarr.last_error] ?? `Last request failed (${bazarr.last_error}).`}
      </Chip>
    );
  }
  return bazarr.last_ok_at ? (
    <Chip tone="ok" icon="✓">
      Working <RelTime at={bazarr.last_ok_at} />
    </Chip>
  ) : (
    <Chip tone="neutral">Not used yet</Chip>
  );
}

/** The instance's optional Bazarr connection: set it up, test it, remove it. */
export function BazarrCard({ inst }: { inst: Instance }) {
  const qc = useQueryClient();
  const [editing, setEditing] = useState(false);
  const bazarr = inst.bazarr;
  const test = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/instances/{id}/bazarr/test", {
          params: { path: { id: inst.id } },
          body: { base_url: bazarr.base_url ?? "", allow_http: bazarr.allow_http },
        }),
      ),
    onSettled: () => void qc.invalidateQueries({ queryKey: keys.instances }),
  });
  const usedFor = inst.settings.subtitle_fix === "bazarr";

  return (
    <Card>
      <h2 className={ui.cardTitle}>Bazarr</h2>
      <div className={s.stack}>
        <p className={ui.hint}>
          Fetch a missing subtitle through Bazarr instead of searching for a whole new release.
          Choose it under Settings → Hunting → Subtitle-only findings.
        </p>
        {bazarr.configured ? (
          <>
            <dl className={s.facts}>
              <dt>URL</dt>
              <dd className={s.url}>
                {bazarr.base_url}
                {bazarr.allow_http && (
                  <>
                    {" "}
                    <Chip tone="warn" icon="⚠">
                      Plain HTTP allowed
                    </Chip>
                  </>
                )}
              </dd>
              <dt>Version</dt>
              <dd>{bazarr.version ?? "unknown"}</dd>
              <dt>API key</dt>
              <dd>{bazarr.api_key_set ? "Stored (never shown)" : "missing"}</dd>
              <dt>Status</dt>
              <dd>
                <Status bazarr={bazarr} />
              </dd>
              <dt>Used for subtitles</dt>
              <dd>{usedFor ? "yes" : "no"}</dd>
            </dl>
            <div className={ui.actions}>
              <Button size="sm" onClick={() => setEditing(true)}>
                Edit
              </Button>
              <Button size="sm" busy={test.isPending} onClick={() => test.mutate()}>
                Test connection
              </Button>
              <Confirm
                trigger={
                  <Button size="sm" variant="danger">
                    Remove
                  </Button>
                }
                title="Remove the Bazarr connection?"
                description={
                  usedFor
                    ? "Subtitle-only findings go back to being reported only. Nothing changes in Bazarr."
                    : "Nothing changes in Bazarr."
                }
                confirmLabel="Remove connection"
                onConfirm={async () => {
                  await unwrap(
                    api.DELETE("/api/v1/instances/{id}/bazarr", {
                      params: { path: { id: inst.id } },
                    }),
                  );
                  await qc.invalidateQueries({ queryKey: keys.instances });
                }}
              />
            </div>
            <div role="status">
              {test.data?.ok && (
                <Chip tone="ok" icon="✓">
                  Connected{test.data.version ? ` · Bazarr ${test.data.version}` : ""}
                </Chip>
              )}
              {test.data && !test.data.ok && (
                <Alert tone="danger" icon="✕">
                  <strong>Connection failed</strong>
                  <span>{test.data.message ?? bazarrTestText(test.data.code)}</span>
                </Alert>
              )}
            </div>
            <ErrorText error={test.error} />
            {inst.kind === "radarr" && (
              <ExtraFilesFix inst={inst} note={WARNING_LABEL.extras_not_imported} />
            )}
          </>
        ) : (
          <div className={ui.actions}>
            <Button size="sm" onClick={() => setEditing(true)}>
              Connect Bazarr
            </Button>
          </div>
        )}
      </div>
      {editing && <BazarrForm inst={inst} open={editing} onOpenChange={setEditing} />}
    </Card>
  );
}
