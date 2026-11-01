import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { api, ApiError, unwrap, type Schemas } from "../../api/client";
import { keys, type Instance } from "../../api/queries";
import {
  Alert,
  Button,
  Checkbox,
  Chip,
  ErrorText,
  Field,
  Modal,
  Select,
  ui,
} from "../../components/ui";
import { testErrorText } from "../../lib/format";
import s from "./Instances.module.css";

type Kind = Schemas["ArrKind"];

const NAME_MAX = 64;
const URL_MAX = 512;
const KEY_MAX = 128;

interface Draft {
  kind: Kind;
  name: string;
  base_url: string;
  api_key: string;
  allow_http: boolean;
}

function validate(d: Draft, editing: Instance | undefined) {
  const errors: Partial<Record<keyof Draft, string>> = {};
  const name = d.name.trim();
  if (!name) errors.name = "Enter a name.";
  else if (name.length > NAME_MAX) errors.name = `At most ${NAME_MAX} characters.`;

  const url = d.base_url.trim();
  if (!/^https?:\/\/[^\s/?#]+/i.test(url)) {
    errors.base_url = "Enter a URL starting with https:// (or http://).";
  } else if (url.length > URL_MAX) {
    errors.base_url = `At most ${URL_MAX} characters.`;
  } else if (/^http:/i.test(url) && !d.allow_http) {
    errors.base_url = "Plain HTTP needs “Allow plain HTTP” below.";
  }

  const key = d.api_key.trim();
  if (key.length > KEY_MAX) errors.api_key = `At most ${KEY_MAX} characters.`;
  else if (!editing && !key)
    errors.api_key = "Enter the API key from the *arr's Settings → General.";
  else if (editing && !key && url !== editing.base_url) {
    errors.api_key = "Changing the URL needs the API key again.";
  }
  return errors;
}

/** Add or edit an instance. The API key is write-only: never pre-filled, never echoed. */
export function InstanceForm({
  instance,
  open,
  onOpenChange,
  onSaved,
}: {
  instance?: Instance;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSaved?: (inst: Instance) => void;
}) {
  const qc = useQueryClient();
  const initial: Draft = {
    kind: instance?.kind ?? "radarr",
    name: instance?.name ?? "",
    base_url: instance?.base_url ?? "",
    api_key: "",
    allow_http: instance?.allow_http ?? false,
  };
  const [draft, setDraft] = useState<Draft>(initial);
  const [touched, setTouched] = useState(false);
  const [testTried, setTestTried] = useState(false);
  const [serverKeyError, setServerKeyError] = useState<string | null>(null);
  const [serverNameError, setServerNameError] = useState<string | null>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const keyInput = useRef<HTMLInputElement>(null);
  const httpWarning = useId();
  const errors = validate(draft, instance);
  const hasErrors = Object.keys(errors).length > 0;

  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => {
    setDraft((d) => ({ ...d, [k]: v }));
    if (k === "api_key" || k === "base_url") setServerKeyError(null);
    if (k === "name") setServerNameError(null);
    test.reset();
  };

  const test = useMutation({
    mutationFn: () => {
      const key = draft.api_key.trim();
      const body: Schemas["ConnectionTest"] = {
        kind: draft.kind,
        base_url: draft.base_url.trim(),
        allow_http: draft.allow_http,
      };
      // Editing without a new key: the server tests with the stored one (same URL only).
      if (key) body.api_key = key;
      else if (instance) body.instance_id = instance.id;
      return unwrap(api.POST("/api/v1/instances/test", { body }));
    },
  });

  const save = useMutation({
    mutationFn: async () => {
      const key = draft.api_key.trim();
      if (!instance) {
        return unwrap(
          api.POST("/api/v1/instances", {
            body: {
              kind: draft.kind,
              name: draft.name.trim(),
              base_url: draft.base_url.trim(),
              api_key: key,
              allow_http: draft.allow_http,
            },
          }),
        );
      }
      // PATCH only what changed.
      const body: Schemas["InstancePatch"] = {};
      if (draft.name.trim() !== instance.name) body.name = draft.name.trim();
      if (draft.base_url.trim() !== instance.base_url) body.base_url = draft.base_url.trim();
      if (draft.allow_http !== instance.allow_http) body.allow_http = draft.allow_http;
      if (key) body.api_key = key;
      return unwrap(
        api.PATCH("/api/v1/instances/{id}", { params: { path: { id: instance.id } }, body }),
      );
    },
    // Each save sets these afresh: a stale one would stay beside a different answer, and a
    // repeated one would not count as new.
    onMutate: () => {
      setServerKeyError(null);
      setServerNameError(null);
    },
    onSuccess: (inst) => {
      // The detail page reads this list: a new instance goes in before anyone navigates to it,
      // or the page says "Instance not found" until the refetch lands.
      if (!instance)
        qc.setQueryData<Instance[]>(keys.instances, (list) =>
          list?.some((i) => i.id === inst.id) ? list : [...(list ?? []), inst],
        );
      void qc.invalidateQueries({ queryKey: keys.instances });
      void qc.invalidateQueries({ queryKey: keys.stats });
      setDraft((d) => ({ ...d, api_key: "" }));
    },
    onError: (e) => {
      if (e instanceof ApiError && e.code === "api_key_required") setServerKeyError(e.message);
      if (e instanceof ApiError && e.code === "name_taken") setServerNameError(e.message);
    },
  });
  // A taken name or a key the server asks for is that field's problem: shown there, and every
  // such failed save takes focus to it, so a screen reader hears it again on a second try. Keyed
  // on the error object, as the message of a repeated failure is the same string.
  useEffect(() => {
    if (!(save.error instanceof ApiError)) return;
    if (save.error.code === "name_taken") nameInput.current?.focus();
    else if (save.error.code === "api_key_required") keyInput.current?.focus();
  }, [save.error]);

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    // Closing and moving on belong to this dialog only: TanStack drops per-call callbacks once
    // the form is reset or unmounted (the browser closed it regardless), while the hook-level
    // ones would still run and close or navigate away from whatever is open by then.
    if (!hasErrors)
      save.mutate(undefined, {
        onSuccess: (inst) => {
          onOpenChange(false);
          onSaved?.(inst);
        },
      });
  }

  // A test needs only the URL and key. Like Save, the button stays usable and a click on it
  // marks what is wrong, instead of a disabled button that cannot say why.
  const testBlocked = !!errors.base_url || !!errors.api_key;
  function runTest() {
    if (testBlocked) setTestTried(true);
    else test.mutate();
  }
  const show = (k: keyof Draft) => (touched ? errors[k] : undefined);
  const showForTest = (k: keyof Draft) => (touched || testTried ? errors[k] : undefined);
  const keyError = serverKeyError ?? showForTest("api_key");
  const formId = instance ? `instance-form-${instance.id}` : "instance-form-new";
  // A stray click beside the dialog must not throw away a typed URL and key.
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);

  const changeOpen = (o: boolean) => {
    if (!o) {
      setDraft(initial);
      setTouched(false);
      setTestTried(false);
      setServerKeyError(null);
      setServerNameError(null);
      test.reset();
      save.reset();
    }
    onOpenChange(o);
  };

  return (
    <Modal
      open={open}
      onOpenChange={changeOpen}
      title={instance ? `Edit ${instance.name}` : "Add an instance"}
      description="predatarr reads the library through the *arr's API (v3)."
      dirty={dirty}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={() => changeOpen(false)}>
            Cancel
          </Button>
          <Button busy={test.isPending} onClick={runTest}>
            Test connection
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {instance ? "Save instance" : "Add instance"}
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <Field label="Kind" hint={instance ? "The kind cannot change after creation." : undefined}>
          {(p) => (
            <Select
              {...p}
              // The first field to fill in; the kind of a stored instance is fixed.
              data-autofocus={!instance || undefined}
              value={draft.kind}
              disabled={!!instance}
              onChange={(e) => set("kind", e.target.value as Kind)}
            >
              <option value="radarr">Radarr (movies)</option>
              <option value="sonarr">Sonarr (series)</option>
            </Select>
          )}
        </Field>
        <Field label="Name" error={serverNameError ?? show("name")}>
          {(p) => (
            <input
              {...p}
              ref={nameInput}
              data-autofocus={!!instance || undefined}
              className={ui.input}
              value={draft.name}
              maxLength={NAME_MAX}
              placeholder={draft.kind === "radarr" ? "Radarr" : "Sonarr"}
              onChange={(e) => set("name", e.target.value)}
            />
          )}
        </Field>
        <Field
          label="Base URL"
          hint="Include the URL base if the *arr has one, e.g. https://radarr.example.com/radarr"
          error={showForTest("base_url")}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              maxLength={URL_MAX}
              placeholder="https://radarr.example.com"
              value={draft.base_url}
              onChange={(e) => set("base_url", e.target.value)}
            />
          )}
        </Field>
        <Field
          label="API key"
          hint={
            instance?.api_key_set
              ? "A key is stored. Enter a new one to replace it. Changing the URL needs the key again."
              : "Settings → General → API Key in the *arr."
          }
          error={keyError}
        >
          {(p) => (
            <input
              {...p}
              ref={keyInput}
              className={ui.input}
              name="api_key"
              type="password"
              autoComplete="new-password"
              spellCheck={false}
              maxLength={KEY_MAX}
              value={draft.api_key}
              onChange={(e) => set("api_key", e.target.value)}
            />
          )}
        </Field>
        <Checkbox
          label="Allow plain HTTP"
          checked={draft.allow_http}
          onChange={(v) => set("allow_http", v)}
          describedBy={draft.allow_http ? httpWarning : undefined}
        />
        {/* Always rendered, so ticking the box announces the warning (the reason the opt-in
            exists) to a screen reader, which otherwise hears only "checked". Coming back to
            the box, it is heard as the box's description. */}
        <div aria-live="polite" className={draft.allow_http ? undefined : "visually-hidden"}>
          {draft.allow_http && (
            <Alert tone="warn" icon="⚠">
              <span id={httpWarning}>
                Plain HTTP sends the API key unencrypted. Use it only for an *arr on the same host
                or the same Docker network.
              </span>
            </Alert>
          )}
        </div>
      </form>

      <div aria-live="polite" className={s.testResult}>
        {test.data?.ok && (
          <Chip tone="ok" icon="✓">
            Connected{test.data.version ? ` · version ${test.data.version}` : ""}
          </Chip>
        )}
        {test.data && !test.data.ok && (
          <Alert tone="danger" icon="✕">
            <strong>Connection failed</strong>
            <span>{test.data.message ?? testErrorText(test.data.code)}</span>
          </Alert>
        )}
        <ErrorText error={test.error} />
      </div>
      {/* These two show on their fields. */}
      {!(
        save.error instanceof ApiError &&
        (save.error.code === "api_key_required" || save.error.code === "name_taken")
      ) && <ErrorText error={save.error} />}
    </Modal>
  );
}
