import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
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
import { indexerKeys, INDEXER_ERROR, type Indexer } from "./queries";
import s from "./Indexers.module.css";

const NAME_MAX = 64;
const URL_MAX = 512;
const KEY_MAX = 128;

interface Draft {
  name: string;
  protocol: "usenet" | "torrent";
  url: string;
  apiPath: string;
  key: string;
  http: boolean;
  enabled: boolean;
  priority: string;
  timeout: string;
}

function initial(ix: Indexer | null): Draft {
  return {
    name: ix?.name ?? "",
    protocol: ix?.protocol ?? "usenet",
    url: ix?.base_url ?? "",
    apiPath: ix?.api_path ?? "/api",
    key: "",
    http: ix?.allow_http ?? false,
    enabled: ix?.enabled ?? true,
    priority: String(ix?.priority ?? 25),
    timeout: String(ix?.timeout_s ?? 20),
  };
}

/** Add or edit an indexer. The API key is write-only: it is never shown again. */
export function IndexerForm({
  indexer,
  open,
  onOpenChange,
}: {
  indexer: Indexer | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const qc = useQueryClient();
  const [draft, setDraft] = useState(() => initial(indexer));
  const [touched, setTouched] = useState(false);
  const set = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    test.reset();
  };

  const name = draft.name.trim();
  const url = draft.url.trim();
  const key = draft.key.trim();
  const priority = Number(draft.priority);
  const timeout = Number(draft.timeout);
  // A stored key never follows the connection to a different server.
  const moved =
    !!indexer &&
    (url.replace(/\/+$/, "") !== indexer.base_url.replace(/\/+$/, "") ||
      draft.apiPath !== indexer.api_path ||
      draft.protocol !== indexer.protocol);
  const errors = {
    name:
      !name || name.length > NAME_MAX ? `Enter a name of up to ${NAME_MAX} characters.` : undefined,
    url: !/^https?:\/\/[^\s/?#]+/i.test(url)
      ? "Enter a URL starting with https:// (or http://)."
      : url.length > URL_MAX
        ? `At most ${URL_MAX} characters.`
        : /^http:/i.test(url) && !draft.http
          ? 'Plain HTTP needs "Allow plain HTTP" below.'
          : undefined,
    apiPath: !/^\/[A-Za-z0-9/_.-]{0,63}$/.test(draft.apiPath)
      ? "Start with / and use letters, digits and / _ . - only."
      : undefined,
    key:
      key.length > KEY_MAX
        ? `At most ${KEY_MAX} characters.`
        : !key && (!indexer || moved)
          ? indexer
            ? "Changing the URL, API path or protocol needs the API key again."
            : "Enter the indexer's API key."
          : undefined,
    priority: !(priority >= 1 && priority <= 50) ? "1–50." : undefined,
    timeout: !(timeout >= 5 && timeout <= 25) ? "5–25 seconds." : undefined,
  };
  const invalid = Object.values(errors).some(Boolean);

  const body = () => ({
    name,
    protocol: draft.protocol,
    base_url: url,
    api_path: draft.apiPath,
    allow_http: draft.http,
    enabled: draft.enabled,
    priority,
    timeout_s: timeout,
    ...(key ? { api_key: key } : {}),
  });

  const test = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/indexers/test", {
          body: {
            base_url: url,
            api_path: draft.apiPath,
            allow_http: draft.http,
            timeout_s: timeout,
            ...(key ? { api_key: key } : {}),
            ...(indexer ? { indexer_id: indexer.id } : {}),
          },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.all }),
  });
  const save = useMutation({
    mutationFn: () =>
      indexer
        ? unwrap(
            api.PUT("/api/v1/indexers/{id}", {
              params: { path: { id: indexer.id } },
              body: body(),
            }),
          )
        : unwrap(api.POST("/api/v1/indexers", { body: body() })),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: indexerKeys.all });
      onOpenChange(false);
    },
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    if (!invalid) save.mutate();
  }
  const formId = `indexer-form-${indexer?.id ?? "new"}`;
  const show = (m: string | undefined) => (touched ? m : undefined);

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={indexer ? `Edit ${indexer.name}` : "Add an indexer"}
      description="A Newznab (usenet) or Torznab (torrent) indexer. predatarr keeps its key; the instances only get predatarr's own address and key."
      wide
      footer={
        <>
          <Button
            busy={test.isPending}
            disabled={!!errors.url || !!errors.apiPath || !!errors.key}
            onClick={() => test.mutate()}
          >
            Test indexer
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            Save
          </Button>
        </>
      }
    >
      <form id={formId} className={s.form} onSubmit={submit} noValidate>
        <div className={s.two}>
          <Field label="Name" error={show(errors.name)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                maxLength={NAME_MAX}
                autoComplete="off"
                value={draft.name}
                onChange={(e) => set({ name: e.target.value })}
              />
            )}
          </Field>
          <Field label="Protocol">
            {(p) => (
              <Select
                {...p}
                value={draft.protocol}
                onChange={(e) => set({ protocol: e.target.value as Draft["protocol"] })}
              >
                <option value="usenet">Usenet (Newznab)</option>
                <option value="torrent">Torrent (Torznab)</option>
              </Select>
            )}
          </Field>
        </div>
        <Field label="Indexer URL" error={show(errors.url)}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              maxLength={URL_MAX}
              placeholder="https://indexer.example.com"
              value={draft.url}
              onChange={(e) => set({ url: e.target.value })}
            />
          )}
        </Field>
        <div className={s.two}>
          <Field label="API path" hint="Usually /api." error={show(errors.apiPath)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                autoComplete="off"
                spellCheck={false}
                value={draft.apiPath}
                onChange={(e) => set({ apiPath: e.target.value })}
              />
            )}
          </Field>
          <Field
            label="Indexer API key"
            hint={
              indexer?.api_key_set
                ? "A key is stored. Enter a new one to replace it."
                : "From the indexer's account page."
            }
            error={show(errors.key)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                name="indexer_api_key"
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                maxLength={KEY_MAX}
                value={draft.key}
                onChange={(e) => set({ key: e.target.value })}
              />
            )}
          </Field>
        </div>
        <div className={s.two}>
          <Field label="Priority" hint="Lower is preferred." error={show(errors.priority)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                min={1}
                max={50}
                value={draft.priority}
                onChange={(e) => set({ priority: e.target.value })}
              />
            )}
          </Field>
          <Field label="Timeout (seconds)" error={show(errors.timeout)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                min={5}
                max={25}
                value={draft.timeout}
                onChange={(e) => set({ timeout: e.target.value })}
              />
            )}
          </Field>
        </div>
        <Checkbox
          label="Use this indexer"
          checked={draft.enabled}
          onChange={(v) => set({ enabled: v })}
        />
        <Checkbox
          label="Allow plain HTTP"
          checked={draft.http}
          onChange={(v) => set({ http: v })}
        />
        {draft.http && (
          <Alert tone="warn" icon="⚠">
            <span>
              Plain HTTP sends the indexer's API key unencrypted. Use it only on a trusted network.
            </span>
          </Alert>
        )}
      </form>
      <div aria-live="polite">
        {test.data?.ok && (
          <Chip tone="ok" icon="✓">
            Works · {test.data.caps?.modes.join(", ")} · {test.data.caps?.categories.length ?? 0}{" "}
            categories
          </Chip>
        )}
        {test.data && !test.data.ok && (
          <Alert tone="danger" icon="✕">
            <strong>Test failed</strong>
            <span>
              {INDEXER_ERROR[test.data.code ?? ""] ??
                test.data.message ??
                "The indexer did not answer."}
            </span>
          </Alert>
        )}
        <ErrorText error={test.error} />
      </div>
      <ErrorText error={save.error} />
    </Modal>
  );
}
