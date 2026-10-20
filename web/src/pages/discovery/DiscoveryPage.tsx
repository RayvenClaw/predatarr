import { useState } from "react";
import { useInstances } from "../../api/queries";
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
  PageHeader,
  Skeleton,
  ui,
} from "../../components/ui";
import { formatCount, formatRelative } from "../../lib/format";
import { toDraft, type DiscoverySettings, type RuleOut } from "./model";
import { RuleEditor } from "./RuleEditor";
import {
  useDeleteRule,
  useDiscoverySettings,
  useDiscoveryStatus,
  usePatchSettings,
  useRules,
} from "./queries";
import s from "./Discovery.module.css";

const HOUR = 3600;

function NumberSetting({
  label,
  hint,
  value,
  min,
  max,
  scale = 1,
  onSave,
}: {
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  scale?: number;
  /** `revert` puts the stored value back when the save fails. */
  onSave: (v: number, revert: () => void) => void;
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
  return (
    <Field label={label} hint={hint} error={valid ? undefined : `Use ${min} – ${max}.`}>
      {(p) => (
        <input
          {...p}
          className={ui.input}
          type="number"
          min={min}
          max={max}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onBlur={() => {
            if (valid && n * scale !== value)
              onSave(n * scale, () => setText(String(value / scale)));
          }}
        />
      )}
    </Field>
  );
}

function SettingsCard({ settings }: { settings: DiscoverySettings }) {
  const patch = usePatchSettings();
  const save = (p: Partial<DiscoverySettings>, onError?: () => void) =>
    patch.mutate(p, { onError });
  return (
    <Card>
      <h2 className={ui.cardTitle}>Settings</h2>
      <Checkbox
        label="Check AniList automatically"
        hint="Off: only “Check now” on the Upcoming page runs discovery."
        checked={settings.discovery_enabled}
        onChange={(discovery_enabled) => save({ discovery_enabled })}
      />
      <div className={s.editorRow}>
        <NumberSetting
          label="Check every (hours)"
          value={settings.fetch_interval}
          min={6}
          max={168}
          scale={HOUR}
          onSave={(fetch_interval, revert) => save({ fetch_interval }, revert)}
        />
        <NumberSetting
          label="Seasons ahead"
          hint="0 = the current season only."
          value={settings.seasons_ahead}
          min={0}
          max={4}
          onSave={(seasons_ahead, revert) => save({ seasons_ahead }, revert)}
        />
        <NumberSetting
          label="Automatic adds per check"
          hint="0 turns automatic adding off everywhere."
          value={settings.max_adds_per_run}
          min={0}
          max={100}
          onSave={(max_adds_per_run, revert) => save({ max_adds_per_run }, revert)}
        />
        <NumberSetting
          label="Sonarr changes per day"
          hint="Approvals count too."
          value={settings.max_adds_per_day}
          min={1}
          max={500}
          onSave={(max_adds_per_day, revert) => save({ max_adds_per_day }, revert)}
        />
      </div>
      <Checkbox
        label="Fall back to Kitsu while AniList is down"
        checked={settings.kitsu_fallback}
        onChange={(kitsu_fallback) => save({ kitsu_fallback })}
      />
      <Checkbox
        label="Fall back to Jikan (MyAnimeList) as a last resort"
        hint="Unofficial and often slow."
        checked={settings.jikan_fallback}
        onChange={(jikan_fallback) => save({ jikan_fallback })}
      />
      <ErrorText error={patch.error} />
    </Card>
  );
}

const SOURCES: [string, string][] = [
  ["anilist", "AniList"],
  ["arm", "ARM (TVDB mapping)"],
  ["kometa", "Kometa Anime-IDs"],
  ["fribb", "Fribb anime-lists"],
  ["kitsu", "Kitsu"],
  ["jikan", "Jikan"],
];

function SourcesCard() {
  const status = useDiscoveryStatus();
  if (!status.data) return null;
  const st = status.data;
  const health = st.sources as unknown as Record<
    string,
    { last_ok_at?: number | null; last_error_at?: number | null; last_error?: string | null }
  >;
  return (
    <Card>
      <h2 className={ui.cardTitle}>Sources</h2>
      <table className={ui.table}>
        <thead>
          <tr>
            <th scope="col">Source</th>
            <th scope="col">Last success</th>
            <th scope="col">Last error</th>
          </tr>
        </thead>
        <tbody>
          {SOURCES.map(([key, name]) => {
            const h = health[key] ?? {};
            const failing = !!h.last_error_at && (!h.last_ok_at || h.last_error_at > h.last_ok_at);
            return (
              <tr key={key}>
                <td>{name}</td>
                <td>{formatRelative(h.last_ok_at)}</td>
                <td>
                  {h.last_error ? (
                    <Chip tone={failing ? "danger" : "neutral"}>
                      {h.last_error.replace(/_/g, " ")} · {formatRelative(h.last_error_at)}
                    </Chip>
                  ) : (
                    "—"
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {st.lists.map((l) => (
        <p key={l.name} className={ui.hint}>
          {l.name}: {formatCount(l.entries)} entries, fetched {formatRelative(l.fetched_at)}
          {l.stale && (
            <>
              {" "}
              <Chip tone="warn">unchanged for 30+ days</Chip>
            </>
          )}
        </p>
      ))}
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
      <Card className={s.ruleRow}>
        <div className={s.rowMain}>
          <h2 className={s.ruleTitle}>
            <button type="button" className={s.rowTitle} onClick={onEdit}>
              {d.name}
            </button>
          </h2>
          <span className={ui.hint}>
            #{rule.position} · {d.match.formats.join(", ")}
            {d.match.countries.length > 0 && ` · ${d.match.countries.join(", ")}`}
            {d.match.min_popularity > 0 &&
              ` · ≥ ${formatCount(d.match.min_popularity)} users`} → {instanceName}{" "}
            {d.sonarr.root_folder}
          </span>
        </div>
        <div className={s.rowChips}>
          <Chip tone={d.action === "add" ? "warn" : "info"}>
            {d.action === "add" ? "Adds automatically" : "Proposes"}
          </Chip>
          {!d.enabled && <Chip tone="neutral">Disabled</Chip>}
          <Button size="sm" onClick={onEdit}>
            Edit
          </Button>
          <Confirm
            trigger={
              <Button size="sm" variant="ghost">
                Delete
              </Button>
            }
            title={`Delete "${d.name}"?`}
            description="Shows it matched stay as they are; nothing in Sonarr changes."
            confirmLabel="Delete rule"
            onConfirm={() => del.mutateAsync(rule.id)}
          />
        </div>
      </Card>
    </li>
  );
}

export function DiscoveryPage() {
  const rules = useRules();
  const settings = useDiscoverySettings();
  const instances = useInstances();
  const sonarrs = (instances.data ?? []).filter((i) => i.kind === "sonarr");
  const [editing, setEditing] = useState<RuleOut | null | "new">(null);
  const instanceName = (id: number) => instances.data?.find((i) => i.id === id)?.name ?? `#${id}`;

  return (
    <>
      <PageHeader
        crumbs={[{ label: "Upcoming anime", to: "/upcoming" }]}
        title="Discovery"
        description="Rules that find upcoming anime on AniList and send them to Sonarr."
        actions={
          <Button
            variant="primary"
            disabled={sonarrs.length === 0}
            onClick={() => setEditing("new")}
          >
            + New rule
          </Button>
        }
      />
      {instances.isSuccess && sonarrs.length === 0 && (
        <Alert tone="info" icon="i">
          Add a Sonarr instance first; discovery rules send shows to it.
        </Alert>
      )}
      <div className={s.discoveryGrid}>
        <div className={s.list}>
          {rules.isPending && <Skeleton height="4rem" />}
          {rules.isError && <ErrorState error={rules.error} onRetry={() => void rules.refetch()} />}
          {rules.data?.length === 0 && (
            <Card>
              <EmptyState title="No discovery rules yet">
                A rule says which upcoming shows you want (formats, genres, popularity) and whether
                to add them automatically or list them for you to pick.
              </EmptyState>
            </Card>
          )}
          {rules.data && rules.data.length > 0 && (
            <ul className={s.list}>
              {rules.data.map((r) => (
                <RuleRow
                  key={r.id}
                  rule={r}
                  instanceName={instanceName(r.definition.sonarr.instance_id)}
                  onEdit={() => setEditing(r)}
                />
              ))}
            </ul>
          )}
        </div>
        <div className={s.list}>
          {settings.data && <SettingsCard settings={settings.data} />}
          {settings.isError && <ErrorState error={settings.error} />}
          <SourcesCard />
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
