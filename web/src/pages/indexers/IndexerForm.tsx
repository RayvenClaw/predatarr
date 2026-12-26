import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import { useLanguages } from "../../api/queries";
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
import { AccountEndField, accountEndError } from "../../components/AccountEnd";
import { LanguagePicker, ORIGINAL_CODE } from "../../components/LanguagePicker";
import { ProxyPicker } from "../../components/ProxyPicker";
import { formatCount, plural } from "../../lib/format";
import { useLeaveGuard } from "../../lib/hooks";
import {
  indexerKeys,
  INDEXER_ERROR,
  searchModes,
  wholeError,
  wholeIn,
  type Indexer,
} from "./queries";
import s from "./Indexers.module.css";

const NAME_MAX = 64;
const URL_MAX = 512;
const KEY_MAX = 128;
/** A daily limit's range; empty means none. */
const LIMIT_MAX = 1_000_000;
const LIMIT_ERROR = `A whole number from 1 to ${formatCount(LIMIT_MAX)}, or empty for no limit.`;
/** The RSS prefetch interval's range in minutes (PREFETCH_MINUTES in src/indexers/service.rs). */
const PREFETCH_MIN = 5;
const PREFETCH_MAX = 120;
/** A cached answer's own maximum age in minutes (CACHE_MAX_AGE_MINUTES in src/http/routes/indexers.rs). */
const CACHE_AGE_MIN = 1;
const CACHE_AGE_MAX = 43_200;
/** Languages MULTi may stand for (MAX_LANGUAGES in src/indexers/multi.rs). */
const MULTI_MAX = 8;

/** Values to start a new indexer from (the Prowlarr import fills these in). */
export interface Prefill {
  name: string;
  protocol: "usenet" | "torrent";
  url: string;
  apiPath: string;
}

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
  queries: string;
  grabs: string;
  interval: string;
  concurrent: string;
  prefetch: string;
  cacheAge: string;
  /** `YYYY-MM-DD`, or empty for none. */
  accountEnd: string;
  ignoresIds: boolean;
  asSonarr: boolean;
  /** What MULTi means there: language codes, `$original` included. */
  multi: string[];
  proxy: number | null;
  queriesUnit: LimitUnit;
  grabsUnit: LimitUnit;
  useReported: boolean;
  /** New indexers only: link it to every instance as it is saved. */
  linkAll: boolean;
}

type LimitUnit = "day" | "rolling" | "hour";

/** What the indexer says about its own limits, for the hint of the checkbox that applies them. */
function reportedHint(ix: Indexer | null): string {
  const r = ix?.reported;
  const found: string[] = [];
  if (r?.api_max) found.push(`${formatCount(r.api_max)} searches per day`);
  if (r?.grab_max) found.push(`${formatCount(r.grab_max)} downloads per day`);
  if (r?.rate_limit != null) found.push(`${formatCount(r.rate_limit)} requests per window`);
  const said = found.length ? `It reports: ${found.join(", ")}.` : "It has not reported any limit.";
  return `${said} The daily figures apply when stricter than yours; an answer saying nothing is left holds it back until its window resets.`;
}

const asUnit = (u: string | undefined): LimitUnit => (u === "rolling" || u === "hour" ? u : "day");

/** What a limit is counted over, as the label of its field. */
const PER: Record<LimitUnit, string> = {
  day: "per day",
  rolling: "per 24 hours",
  hour: "per hour",
};

function initial(ix: Indexer | null, pre?: Prefill): Draft {
  return {
    name: ix?.name ?? pre?.name ?? "",
    protocol: ix?.protocol ?? pre?.protocol ?? "usenet",
    url: ix?.base_url ?? pre?.url ?? "",
    apiPath: ix?.api_path ?? pre?.apiPath ?? "/api",
    queries: ix?.queries_per_day != null ? String(ix.queries_per_day) : "",
    grabs: ix?.grabs_per_day != null ? String(ix.grabs_per_day) : "",
    interval: String(ix?.min_interval_ms ?? 0),
    concurrent: String(ix?.max_concurrent ?? 2),
    prefetch: ix?.rss_prefetch_minutes != null ? String(ix.rss_prefetch_minutes) : "",
    cacheAge: ix?.cache_max_age_minutes != null ? String(ix.cache_max_age_minutes) : "",
    accountEnd: ix?.account_ends_on ?? "",
    ignoresIds: ix?.ignores_ids ?? false,
    asSonarr: ix?.identify_as_sonarr ?? false,
    multi: ix?.multi_languages ?? [],
    proxy: ix?.proxy_id ?? null,
    linkAll: false,
    queriesUnit: asUnit(ix?.queries_unit),
    grabsUnit: asUnit(ix?.grabs_unit),
    useReported: ix?.use_reported_limits ?? false,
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
  prefill,
  open,
  onOpenChange,
}: {
  indexer: Indexer | null;
  prefill?: Prefill;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const qc = useQueryClient();
  const langs = useLanguages();
  const [start] = useState(() => initial(indexer, prefill));
  const [draft, setDraft] = useState(start);
  // A typed key or any other edit is not dropped by a stray Escape or click beside the dialog.
  const dirty = JSON.stringify(draft) !== JSON.stringify(start);
  // The dialog guards its own close; this guards closing or reloading the tab, as the link form.
  useLeaveGuard(open && dirty);
  const [touched, setTouched] = useState(false);
  const [testTried, setTestTried] = useState(false);
  const set = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    test.reset();
    save.reset();
  };

  const name = draft.name.trim();
  const url = draft.url.trim();
  const key = draft.key.trim();
  const priority = Number(draft.priority);
  const timeout = Number(draft.timeout);
  const interval = Number(draft.interval);
  const concurrent = Number(draft.concurrent);
  const limit = (v: string) => (v.trim() === "" ? null : Number(v));
  const queries = limit(draft.queries);
  const grabs = limit(draft.grabs);
  const prefetch = limit(draft.prefetch);
  const cacheAge = limit(draft.cacheAge);
  const badLimit = (n: number | null) =>
    n !== null && !(Number.isInteger(n) && n >= 1 && n <= LIMIT_MAX);
  // A stored key never follows the connection to a different server.
  const moved =
    !!indexer &&
    (url.replace(/\/+$/, "") !== indexer.base_url.replace(/\/+$/, "") ||
      draft.apiPath !== indexer.api_path ||
      draft.protocol !== indexer.protocol);
  // Only a change. On a save the server starts a changed connection over (caps, health, cache); on
  // a test, the stored proxy may clear the indexer's backoff.
  const proxyChanged = draft.proxy !== (indexer?.proxy_id ?? null);
  const proxyChange = proxyChanged ? { proxy_id: draft.proxy } : {};
  // Nor to a proxy it never went through, which would see a plain-http request whole. Over https
  // the proxy cannot read the key, and going direct sends it to no one new.
  const reproxied =
    !!indexer && draft.http && draft.proxy !== null && (proxyChanged || !indexer.allow_http);
  const errors = {
    name: !name || name.length > NAME_MAX ? `Use 1–${NAME_MAX} characters.` : undefined,
    url: !/^https?:\/\/[^\s/?#]+/i.test(url)
      ? "Enter a URL starting with https:// (or http://)."
      : url.length > URL_MAX
        ? `At most ${URL_MAX} characters.`
        : /^http:/i.test(url) && !draft.http
          ? "Plain HTTP needs “Allow plain HTTP” below."
          : undefined,
    apiPath: !/^\/[A-Za-z0-9/_.-]{0,63}$/.test(draft.apiPath)
      ? "Start with / and use letters, digits and / _ . - only."
      : undefined,
    key:
      key.length > KEY_MAX
        ? `At most ${KEY_MAX} characters.`
        : !key && (!indexer || moved || reproxied)
          ? moved
            ? "Changing the address, API path or protocol needs the API key again."
            : indexer
              ? "A proxy can read the key over plain HTTP, so enter it again."
              : "Enter the indexer's API key."
          : undefined,
    priority: wholeError(draft.priority, 1, 50),
    timeout: wholeError(draft.timeout, 5, 25),
    queries: badLimit(queries) ? LIMIT_ERROR : undefined,
    grabs: badLimit(grabs) ? LIMIT_ERROR : undefined,
    interval: wholeError(draft.interval, 0, 60_000),
    concurrent: wholeError(draft.concurrent, 1, 10),
    prefetch:
      prefetch !== null && !wholeIn(draft.prefetch, PREFETCH_MIN, PREFETCH_MAX)
        ? `A whole number from ${PREFETCH_MIN} to ${PREFETCH_MAX}, or empty for off.`
        : undefined,
    cacheAge:
      cacheAge !== null && !wholeIn(draft.cacheAge, CACHE_AGE_MIN, CACHE_AGE_MAX)
        ? `A whole number from ${CACHE_AGE_MIN} to ${formatCount(CACHE_AGE_MAX)}, or empty for the usual.`
        : undefined,
    accountEnd: accountEndError(draft.accountEnd),
    multi:
      draft.multi.length === 1 && draft.multi[0] === ORIGINAL_CODE
        ? "Add the language that comes with the original."
        : undefined,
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
    min_interval_ms: interval,
    max_concurrent: concurrent,
    rss_prefetch_minutes: prefetch,
    cache_max_age_minutes: cacheAge,
    ignores_ids: draft.ignoresIds,
    identify_as_sonarr: draft.asSonarr,
    multi_languages: draft.multi,
    account_ends_on: draft.accountEnd || null,
    ...(indexer === null && draft.linkAll ? { link_all: true } : {}),
    queries_unit: draft.queriesUnit,
    grabs_unit: draft.grabsUnit,
    use_reported_limits: draft.useReported,
    ...(queries !== null ? { queries_per_day: queries } : {}),
    ...(grabs !== null ? { grabs_per_day: grabs } : {}),
    ...proxyChange,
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
            identify_as_sonarr: draft.asSonarr,
            ...(key ? { api_key: key } : {}),
            ...proxyChange,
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
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.all }),
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    setTouched(true);
    // Per call: TanStack drops it once the form is unmounted (the browser closed it regardless),
    // so a late save cannot close another indexer's dialog opened meanwhile.
    if (!invalid) save.mutate(undefined, { onSuccess: () => onOpenChange(false) });
  }
  // A test needs only the connection fields. Like Save, the button stays usable and a click on
  // it marks what is wrong, instead of a disabled button that cannot say why.
  const testBlocked = !!errors.url || !!errors.apiPath || !!errors.key || !!errors.timeout;
  function runTest() {
    if (testBlocked) setTestTried(true);
    else test.mutate();
  }
  const formId = `indexer-form-${indexer?.id ?? "new"}`;
  const show = (m: string | undefined) => (touched ? m : undefined);
  const showForTest = (m: string | undefined) => (touched || testTried ? m : undefined);

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={indexer ? `Edit ${indexer.name}` : "Add an indexer"}
      dirty={dirty}
      busy={save.isPending}
      description="A Newznab (usenet) or Torznab (torrent) indexer. predatarr keeps its key; the instances only get predatarr's own address and key."
      wide
      footer={
        <>
          <Button disabled={save.isPending} onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button busy={test.isPending} onClick={runTest}>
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
        <Field label="Indexer address" error={showForTest(errors.url)}>
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              autoCapitalize="none"
              maxLength={URL_MAX}
              placeholder="https://indexer.example.com"
              value={draft.url}
              onChange={(e) => set({ url: e.target.value })}
            />
          )}
        </Field>
        <div className={s.two}>
          <Field label="API path" hint="Usually /api." error={showForTest(errors.apiPath)}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="none"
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
            error={showForTest(errors.key)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                name="indexer_api_key"
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                autoCapitalize="none"
                maxLength={KEY_MAX}
                value={draft.key}
                onChange={(e) => set({ key: e.target.value })}
              />
            )}
          </Field>
        </div>
        <div className={s.two}>
          <Field
            label="Priority"
            hint="The instance's shared entry takes the lowest number of its linked indexers. predatarr asks all of them either way."
            error={show(errors.priority)}
          >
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
          <Field label="Timeout (seconds)" error={showForTest(errors.timeout)}>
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
        <fieldset className={ui.fieldset}>
          <legend>Limits</legend>
          <p className={ui.hint}>
            Usenet indexers cap API hits and downloads per day. predatarr counts them (UTC days) and
            stops asking when a limit is spent; cached answers keep being served.
          </p>
          <div className={s.limits}>
            <Field
              label={`Searches ${PER[draft.queriesUnit]}`}
              hint="RSS polls count too. Empty: no limit."
              error={show(errors.queries)}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  inputMode="numeric"
                  value={draft.queries}
                  onChange={(e) => set({ queries: e.target.value })}
                />
              )}
            </Field>
            <Field
              label={`Downloads ${PER[draft.grabsUnit]}`}
              hint="Empty: no limit."
              error={show(errors.grabs)}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  inputMode="numeric"
                  value={draft.grabs}
                  onChange={(e) => set({ grabs: e.target.value })}
                />
              )}
            </Field>
            <Field
              label="Search limit counts"
              hint="A rolling window is the last 24 hours, counted by the hour."
            >
              {(p) => (
                <Select
                  {...p}
                  value={draft.queriesUnit}
                  onChange={(e) => set({ queriesUnit: e.target.value as LimitUnit })}
                >
                  <option value="day">Per calendar day (UTC)</option>
                  <option value="rolling">Per rolling 24 hours</option>
                  <option value="hour">Per hour</option>
                </Select>
              )}
            </Field>
            <Field label="Download limit counts">
              {(p) => (
                <Select
                  {...p}
                  value={draft.grabsUnit}
                  onChange={(e) => set({ grabsUnit: e.target.value as LimitUnit })}
                >
                  <option value="day">Per calendar day (UTC)</option>
                  <option value="rolling">Per rolling 24 hours</option>
                  <option value="hour">Per hour</option>
                </Select>
              )}
            </Field>
            <Field label="Minimum time between requests (ms)" error={show(errors.interval)}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  inputMode="numeric"
                  value={draft.interval}
                  onChange={(e) => set({ interval: e.target.value })}
                />
              )}
            </Field>
            <Field label="Requests at once" error={show(errors.concurrent)}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  inputMode="numeric"
                  value={draft.concurrent}
                  onChange={(e) => set({ concurrent: e.target.value })}
                />
              )}
            </Field>
          </div>
        </fieldset>
        <fieldset className={ui.fieldset}>
          <legend>RSS prefetch</legend>
          <p className={ui.hint}>
            predatarr fetches the RSS feeds your instances poll on its own timer, so their polls are
            answered from the cache and the indexer sees one fetch per feed, however many instances
            poll it. It stops while less than a fifth of the day's searches is left.
          </p>
          <Field
            label="Fetch RSS every (minutes)"
            hint={`Empty: off. ${PREFETCH_MIN}–${PREFETCH_MAX}; at most as often as the instances poll (their RSS sync interval).`}
            error={show(errors.prefetch)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={draft.prefetch}
                onChange={(e) => set({ prefetch: e.target.value })}
              />
            )}
          </Field>
        </fieldset>
        <fieldset className={ui.fieldset}>
          <legend>Cache</legend>
          <p className={ui.hint}>
            Search and RSS answers are cached for a while, so the indexer is not asked the same
            thing again. A lifetime replaces the usual ones, up or down: answers are kept for
            exactly this long, and nothing older is served, even when the indexer fails.
          </p>
          <Field
            label="Cache lifetime (minutes)"
            hint={`Empty: the usual (an hour for searches, minutes for RSS). ${CACHE_AGE_MIN}–${formatCount(CACHE_AGE_MAX)}.`}
            error={show(errors.cacheAge)}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                inputMode="numeric"
                value={draft.cacheAge}
                onChange={(e) => set({ cacheAge: e.target.value })}
              />
            )}
          </Field>
        </fieldset>
        <AccountEndField
          value={draft.accountEnd}
          onChange={(accountEnd) => set({ accountEnd })}
          error={show(errors.accountEnd)}
        />
        <ProxyPicker
          legend="Proxy for this indexer"
          hint="A proxy saved under Settings → Proxies. Searches and downloads from this indexer go through it, or fail: they never go out directly instead."
          value={draft.proxy}
          onChange={(proxy) => set({ proxy })}
        />
        <Checkbox
          label="Use this indexer"
          checked={draft.enabled}
          onChange={(v) => set({ enabled: v })}
        />
        {!indexer && (
          <Checkbox
            label="Link to every instance"
            hint="Links it to all your Sonarr and Radarr instances with the usual settings. Change a link later under Instances."
            checked={draft.linkAll}
            onChange={(v) => set({ linkAll: v })}
          />
        )}
        <Checkbox
          label="Also keep to the limits the indexer reports"
          hint={reportedHint(indexer)}
          checked={draft.useReported}
          onChange={(v) => set({ useReported: v })}
        />
        <Checkbox
          label="Search by title, not by ids"
          hint="For an indexer that announces id search (TVDB, IMDb, …) but answers it with releases of other series or movies. predatarr leaves the ids out and searches it by the library title, with the season and episode."
          checked={draft.ignoresIds}
          onChange={(v) => set({ ignoresIds: v })}
        />
        <div>
          <LanguagePicker
            label="MULTi means"
            hint="For an indexer whose MULTi releases always hold the same languages, such as the original and French. Sonarr and Radarr read MULTi as the original alone unless they are told. Leave it empty for an international indexer: there it can mean any language."
            languages={langs.data ?? []}
            allowOriginal
            max={MULTI_MAX}
            value={draft.multi}
            onChange={(multi) => set({ multi })}
            invalid={!!show(errors.multi)}
            describedBy={show(errors.multi) ? `${formId}-multi` : undefined}
          />
          {show(errors.multi) && (
            <span id={`${formId}-multi`} className={ui.fieldError}>
              {errors.multi}
            </span>
          )}
        </div>
        <Checkbox
          label="Identify as Sonarr"
          hint="For an indexer that only lets Sonarr in. Every search and download there, Radarr's too, is sent under Sonarr's name instead of predatarr's. Check the indexer's rules first: it may not allow this."
          checked={draft.asSonarr}
          onChange={(v) => set({ asSonarr: v })}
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
            Works · {searchModes(test.data.caps?.modes ?? [])} ·{" "}
            {plural(test.data.caps?.categories.length ?? 0, "category", "categories")}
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
