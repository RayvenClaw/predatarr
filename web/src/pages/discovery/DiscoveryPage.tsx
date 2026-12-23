import { useRef, useState } from "react";
import { useInstances } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Checkbox,
  Chip,
  Confirm,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  PageHeader,
  RelTime,
  Skeleton,
  Skeletons,
  ui,
  Table,
} from "../../components/ui";
import { formatCount, label, NO_VALUE, plural } from "../../lib/format";
import {
  CATALOGS,
  FORMAT_LABEL,
  SEASONS_AHEAD_MAX,
  SOURCE_ERROR_LABEL,
  SOURCE_LABEL,
  ruleInstance,
  toDraft,
  type DiscoverySettings,
  type RuleOut,
} from "./model";
import { RuleEditor } from "./RuleEditor";
import { wholeText } from "../indexers/queries";
import {
  useDeleteRule,
  useDiscoverySettings,
  useDiscoveryStatus,
  usePatchSettings,
  useRules,
} from "./queries";
import s from "./Discovery.module.css";
import { HELP } from "../../app/help";

const HOUR = 3600;
const DAY = 86_400;

function NumberSetting({
  label,
  hint,
  value,
  min,
  max,
  scale = 1,
  onSave,
  onEdit,
}: {
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  scale?: number;
  /** Saves the value; the promise rejects when the save failed. */
  onSave: (v: number) => Promise<unknown>;
  /** The text was changed, so it may differ from what was saved. */
  onEdit: () => void;
}) {
  const [text, setText] = useState(String(value / scale));
  // Follow the stored value when it changes (a save elsewhere, or this one's answer).
  const [shown, setShown] = useState(value);
  if (value !== shown) {
    setShown(value);
    setText(String(value / scale));
  }
  const n = Number(text);
  const valid = text !== "" && Number.isInteger(n) && n >= min && n <= max;
  // The value on its way to the server: leaving the field right after Enter, before the answer
  // is in, does not send it again.
  const sending = useRef<number | null>(null);
  const commit = () => {
    const v = n * scale;
    if (!valid || v === value || v === sending.current) return;
    sending.current = v;
    void onSave(v)
      // Put the stored value back when the save fails.
      .catch(() => setText(String(value / scale)))
      .finally(() => {
        if (sending.current === v) sending.current = null;
      });
  };
  return (
    <Field label={label} hint={hint} error={valid ? undefined : wholeText(min, max)}>
      {(p) => (
        <input
          {...p}
          className={ui.input}
          type="number"
          min={min}
          max={max}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            onEdit();
          }}
          // Saved as the field is left, or on Enter as in a form.
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
          }}
        />
      )}
    </Field>
  );
}

function SettingsCard({ settings }: { settings: DiscoverySettings }) {
  const patch = usePatchSettings();
  // "Saved." holds until the next edit or save, so it never stands beside a value not yet sent.
  const [saved, setSaved] = useState(false);
  const edited = () => setSaved(false);
  /** Saves `p`; the promise rejects when the save failed (its error shows below). */
  const save = (p: Partial<DiscoverySettings>) => {
    setSaved(false);
    // A per-call onSuccess runs for the latest save only, so an earlier one answering late
    // says nothing.
    return patch.mutateAsync(p, { onSuccess: () => setSaved(true) });
  };
  // A checkbox follows the stored value, so it has nothing to put back; a failure shows below.
  const toggle = (p: Partial<DiscoverySettings>) => void save(p).catch(() => {});
  return (
    <Card className={s.settings}>
      <h2 className={cx(ui.cardTitle, ui.flush)}>Settings</h2>
      <Checkbox
        label="Check the sources automatically"
        hint="Off: only “Check now” on the Upcoming page runs discovery."
        checked={settings.discovery_enabled}
        onChange={(discovery_enabled) => toggle({ discovery_enabled })}
      />
      <div className={s.editorRow}>
        <NumberSetting
          label="Check every (hours)"
          value={settings.fetch_interval}
          min={6}
          max={168}
          scale={HOUR}
          onSave={(fetch_interval) => save({ fetch_interval })}
          onEdit={edited}
        />
        <NumberSetting
          label="Broadcast seasons ahead"
          hint="Winter, Spring, Summer, Fall. 0 = the current one only."
          value={settings.seasons_ahead}
          min={0}
          max={SEASONS_AHEAD_MAX}
          onSave={(seasons_ahead) => save({ seasons_ahead })}
          onEdit={edited}
        />
        <NumberSetting
          label="Automatic adds per check"
          hint="0 turns automatic adding off everywhere."
          value={settings.max_adds_per_run}
          min={0}
          max={100}
          onSave={(max_adds_per_run) => save({ max_adds_per_run })}
          onEdit={edited}
        />
        <NumberSetting
          label="Sonarr and Radarr changes per day"
          hint="Approvals count too."
          value={settings.max_adds_per_day}
          min={1}
          max={500}
          onSave={(max_adds_per_day) => save({ max_adds_per_day })}
          onEdit={edited}
        />
      </div>
      <div className={s.editorRow}>
        <NumberSetting
          label="Stop trying to map a show after (days)"
          hint="Counted from its start date."
          value={settings.unmapped_give_up_days}
          min={1}
          max={365}
          onSave={(unmapped_give_up_days) => save({ unmapped_give_up_days })}
          onEdit={edited}
        />
        <NumberSetting
          label="Look back (days)"
          hint="A show that started this long ago still counts."
          value={settings.lookback_days}
          min={0}
          max={60}
          onSave={(lookback_days) => save({ lookback_days })}
          onEdit={edited}
        />
        <NumberSetting
          label="AniList pages per check"
          hint="50 shows a page."
          value={settings.max_pages}
          min={1}
          max={100}
          onSave={(max_pages) => save({ max_pages })}
          onEdit={edited}
        />
        <NumberSetting
          label="AniList requests per minute"
          hint="AniList allows 30."
          value={settings.anilist_rpm}
          min={1}
          max={30}
          onSave={(anilist_rpm) => save({ anilist_rpm })}
          onEdit={edited}
        />
        <NumberSetting
          label="Refresh the ID lists every (days)"
          hint="The lists that link AniList to TVDB and TMDB."
          value={settings.mapping_list_refresh}
          min={1}
          max={30}
          scale={DAY}
          onSave={(mapping_list_refresh) => save({ mapping_list_refresh })}
          onEdit={edited}
        />
      </div>
      {/* Each change saves at once; this says it did (there is no Save button to watch). */}
      <p className={cx(ui.hint, s.note)} role="status">
        {patch.isPending ? "Saving…" : saved ? "Saved." : ""}
      </p>
      <ErrorText error={patch.error} />
    </Card>
  );
}

function SourcesCard() {
  const status = useDiscoveryStatus();
  if (status.isError && !status.data)
    return (
      <Card>
        <ErrorState
          title="Could not load the sources"
          error={status.error}
          onRetry={() => void status.refetch()}
        />
      </Card>
    );
  if (!status.data) return null;
  const st = status.data;
  const health = st.sources as unknown as Record<
    string,
    { last_ok_at?: number | null; last_error_at?: number | null; last_error?: string | null }
  >;
  return (
    <Card>
      <h2 className={ui.cardTitle}>Sources</h2>
      <div className={cx(ui.tableWrap, s.sources)}>
        <Table aria-label="Sources">
          <thead>
            <tr>
              <th scope="col">Source</th>
              <th scope="col" className={ui.nowrap}>
                Last success
              </th>
              <th scope="col" className={s.errorCol}>
                Last error
              </th>
            </tr>
          </thead>
          <tbody>
            {Object.entries(SOURCE_LABEL).map(([key, name]) => {
              const h = health[key] ?? {};
              const failing =
                !!h.last_error_at && (!h.last_ok_at || h.last_error_at > h.last_ok_at);
              return (
                <tr key={key}>
                  <td>{name}</td>
                  <td>
                    <RelTime at={h.last_ok_at} />
                  </td>
                  <td>
                    {h.last_error ? (
                      // Wraps: a long reason must not push the table sideways on a phone.
                      <Chip tone={failing ? "danger" : "neutral"} wrap>
                        {/* One run of text: loose in the chip's flex box, the reason, the dot
                            and the time stood as three columns. */}
                        <span>
                          {label(SOURCE_ERROR_LABEL, h.last_error)} ·{" "}
                          <RelTime at={h.last_error_at} />
                        </span>
                      </Chip>
                    ) : (
                      NO_VALUE
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </Table>
      </div>
      {st.lists.length > 0 && (
        <ul className={cx(ui.list, s.idLists)} aria-label="ID lists">
          {st.lists.map((l) => (
            <li key={l.name} className={ui.hint}>
              {l.name}: {plural(l.entries, "entry", "entries")}, fetched{" "}
              <RelTime at={l.fetched_at} />{" "}
              {l.stale && <Chip tone="warn">Unchanged for 30+ days</Chip>}
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
}

function RuleRow({
  rule,
  instanceName,
  onEdit,
}: {
  rule: RuleOut;
  instanceName: string;
  onEdit: () => void;
}) {
  const del = useDeleteRule();
  const d = toDraft(rule.definition);
  return (
    <li>
      <Card>
        {/* The name with what the rule does beside it, its buttons at the card's corner; they
            shared one row with the chips, which then read as buttons too. */}
        <div className={s.ruleHead}>
          <h2 className={ui.rowTitle}>
            {/* A link-styled button: the shared row title only styles links. */}
            <button type="button" className={s.rowTitle} onClick={onEdit}>
              {d.name}
            </button>
          </h2>
          <span className={s.rowChips}>
            <Chip tone={d.action === "add" ? "warn" : "info"}>
              {d.action === "add" ? "Adds automatically" : "Proposes"}
            </Chip>
            {!d.enabled && <Chip tone="neutral">Disabled</Chip>}
          </span>
          {/* Edit and Delete wrap together: one by one, Delete ended alone on a phone's line. */}
          <span className={s.ruleButtons}>
            <Button size="sm" onClick={onEdit} aria-label={`Edit ${d.name}`}>
              Edit
            </Button>
            <Confirm
              trigger={
                <Button size="sm" variant="danger" aria-label={`Delete ${d.name}`}>
                  Delete
                </Button>
              }
              title={`Delete “${d.name}”?`}
              description={`What it matched stays as it is; nothing in ${d.kind === "radarr" ? "Radarr" : "Sonarr"} changes.`}
              confirmLabel="Delete rule"
              onConfirm={() => del.mutateAsync(rule.id)}
            />
          </span>
        </div>
        <span className={ui.hint}>
          Order {rule.position} ·{" "}
          {d.catalog === "anime"
            ? (d.kind === "radarr" ? ["MOVIE"] : d.match.formats)
                .map((f) => FORMAT_LABEL[f] ?? f)
                .join(", ")
            : d.catalog === "series"
              ? "Series"
              : "Movies"}
          {d.match.countries.length > 0 && ` · ${d.match.countries.join(", ")}`}
          {d.match.min_popularity > 0 &&
            ` · ≥ ${formatCount(d.match.min_popularity)}${d.catalog === "anime" ? " AniList users" : ""}`}{" "}
          → {instanceName} {d[d.kind].root_folder}
        </span>
      </Card>
    </li>
  );
}

export function DiscoveryPage() {
  const rules = useRules();
  const settings = useDiscoverySettings();
  const instances = useInstances();
  // Rules send shows to Sonarr and films to Radarr: either kind is enough to start.
  const arrs = instances.data ?? [];
  const [editing, setEditing] = useState<RuleOut | null | "new">(null);
  const instanceName = (id: number) => instances.data?.find((i) => i.id === id)?.name ?? `#${id}`;

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Upcoming", to: "/upcoming" }]}
        title="Discovery"
        help={HELP.discovery}
        description="Rules that find upcoming anime, series and movies and send them to Sonarr or Radarr."
        actions={
          <Button variant="primary" disabled={arrs.length === 0} onClick={() => setEditing("new")}>
            <span aria-hidden="true">+</span> New rule
          </Button>
        }
      />
      {instances.isSuccess && arrs.length === 0 && (
        <Alert tone="info" icon="i">
          Add a Sonarr or Radarr instance first; discovery rules send shows and movies to them.
        </Alert>
      )}
      <div className={s.discoveryGrid}>
        <div className={s.list}>
          {rules.isPending && (
            <Skeletons label="Loading rules…">
              <Skeleton height="4rem" />
            </Skeletons>
          )}
          {rules.isError && <ErrorState error={rules.error} onRetry={() => void rules.refetch()} />}
          {rules.data?.length === 0 && (
            <Card>
              <EmptyState
                title="No discovery rules yet"
                action={
                  <Button
                    variant="primary"
                    disabled={arrs.length === 0}
                    onClick={() => setEditing("new")}
                  >
                    Create a rule
                  </Button>
                }
              >
                A rule says which upcoming anime, series or movies you want and whether to add them
                automatically or list them for you to pick.
              </EmptyState>
            </Card>
          )}
          {rules.data && rules.data.length > 0 && (
            <>
              {CATALOGS.map(({ key, label: heading, source }) => {
                const own = rules.data.filter((r) => (r.definition.catalog ?? "anime") === key);
                if (own.length === 0) return null;
                return (
                  <section key={key} className={s.list} aria-label={`${heading} rules`}>
                    <h2 className={s.catalogTitle}>
                      {heading} <span className={ui.hint}>from {source}</span>
                    </h2>
                    <ul className={s.list}>
                      {own.map((r) => (
                        <RuleRow
                          key={r.id}
                          rule={r}
                          instanceName={instanceName(ruleInstance(r.definition))}
                          onEdit={() => setEditing(r)}
                        />
                      ))}
                    </ul>
                  </section>
                );
              })}
            </>
          )}
          {/* Under the rules, where its three columns have room: in the side column every cell
              wrapped and the page ran twice as long on the right as on the left. */}
          <SourcesCard />
        </div>
        <div className={s.aside}>
          {settings.data && <SettingsCard settings={settings.data} />}
          {settings.isError && (
            <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
          )}
        </div>
      </div>
      {editing !== null && (
        <RuleEditor
          key={editing === "new" ? "new" : editing.id}
          rule={editing === "new" ? null : editing}
          open
          onOpenChange={(o) => !o && setEditing(null)}
        />
      )}
    </>
  );
}
