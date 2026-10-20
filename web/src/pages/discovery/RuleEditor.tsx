import { useState, type ReactNode } from "react";
import { useInstances } from "../../api/queries";
import { Button, Checkbox, ErrorText, Field, Modal, Select, ui } from "../../components/ui";
import {
  GENRES,
  MONITOR_LABEL,
  SERIES_FORMATS,
  FORMAT_LABEL,
  blankRule,
  reasonText,
  splitList,
  toDraft,
  type RuleDraft,
  type RuleOut,
} from "./model";
import { usePreviewRule, useSaveRule, useSonarrOptions } from "./queries";
import s from "./Discovery.module.css";

type Formats = RuleDraft["match"]["formats"];

function Fieldset({ legend, children }: { legend: string; children: ReactNode }) {
  return (
    <fieldset className={ui.fieldset}>
      <legend>{legend}</legend>
      {children}
    </fieldset>
  );
}

function toggle<T>(list: readonly T[], value: T): T[] {
  return list.includes(value) ? list.filter((v) => v !== value) : [...list, value];
}

/** Client-side checks mirroring the server's (it re-validates everything). */
export function ruleErrors(def: RuleDraft): Record<string, string> {
  const e: Record<string, string> = {};
  const name = def.name.trim();
  if (name === "" || name.length > 64) e.name = "Use 1–64 characters.";
  if (def.match.formats.length === 0) e.formats = "Pick at least one format.";
  if (def.match.countries.some((c) => !/^[A-Z]{2}$/.test(c)))
    e.countries = "Use two-letter country codes such as JP, CN, KR.";
  if (!def.sonarr.instance_id) e.instance = "Pick a Sonarr instance.";
  if (!def.sonarr.root_folder) e.root = "Pick a root folder.";
  if (!def.sonarr.quality_profile_id) e.profile = "Pick a quality profile.";
  if (def.sonarr.tags.some((t) => !/^[a-z0-9-]{1,32}$/.test(t)))
    e.tags = "Tags use a–z, 0–9 and '-' only.";
  for (const list of [
    def.match.title_exclude,
    def.match.tags.exclude_any,
    def.match.tags.include_any,
  ]) {
    if (list.some((t) => t.length > 64)) e.lists = "Entries are at most 64 characters.";
  }
  return e;
}

export function RuleEditor({
  rule,
  open,
  onOpenChange,
}: {
  rule: RuleOut | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const instances = useInstances();
  const sonarrs = (instances.data ?? []).filter((i) => i.kind === "sonarr");
  const [def, setDef] = useState<RuleDraft>(() => (rule ? toDraft(rule.definition) : blankRule(0)));
  const [position, setPosition] = useState(rule?.position ?? 0);
  const [titleExclude, setTitleExclude] = useState(def.match.title_exclude.join(", "));
  const [tagExclude, setTagExclude] = useState(def.match.tags.exclude_any.join(", "));
  const [countries, setCountries] = useState(def.match.countries.join(", "));
  const [sonarrTags, setSonarrTags] = useState(def.sonarr.tags.join(", "));
  const [touched, setTouched] = useState(false);
  // A new rule defaults to the first Sonarr and its first folder/profile, derived at render.
  const instanceId = def.sonarr.instance_id || sonarrs[0]?.id || 0;
  const options = useSonarrOptions(instanceId);
  const rootFolder = def.sonarr.root_folder || (rule ? "" : (options.data?.root_folders[0] ?? ""));
  const profileId =
    def.sonarr.quality_profile_id || (rule ? 0 : (options.data?.quality_profiles[0]?.id ?? 0));
  const save = useSaveRule();
  const preview = usePreviewRule();

  // Text fields are parsed into the definition on every keystroke.
  const full: RuleDraft = {
    ...def,
    match: {
      ...def.match,
      title_exclude: splitList(titleExclude),
      countries: splitList(countries).map((c) => c.toUpperCase()),
      tags: { ...def.match.tags, exclude_any: splitList(tagExclude) },
    },
    sonarr: {
      ...def.sonarr,
      instance_id: instanceId,
      root_folder: rootFolder,
      quality_profile_id: profileId,
      tags: splitList(sonarrTags),
    },
  };
  const errors = ruleErrors(full);
  const show = (k: string) => (touched ? errors[k] : undefined);
  const set = (patch: Partial<RuleDraft>) => setDef((d) => ({ ...d, ...patch }));
  const setMatch = (patch: Partial<RuleDraft["match"]>) =>
    setDef((d) => ({ ...d, match: { ...d.match, ...patch } }));
  const setSonarr = (patch: Partial<RuleDraft["sonarr"]>) =>
    setDef((d) => ({ ...d, sonarr: { ...d.sonarr, ...patch } }));
  const exclude = def.match.genres.exclude_any;

  const submit = () => {
    setTouched(true);
    if (Object.keys(errors).length > 0) return;
    save.mutate(
      { id: rule?.id, position, definition: { ...full, name: full.name.trim() } },
      { onSuccess: () => onOpenChange(false) },
    );
  };

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      wide
      title={rule ? `Edit "${rule.definition.name}"` : "New discovery rule"}
      description="Which upcoming shows match, and what happens in Sonarr."
      footer={
        <>
          <Button onClick={() => preview.mutate(full)} busy={preview.isPending}>
            Preview
          </Button>
          <Button variant="primary" busy={save.isPending} onClick={submit}>
            {rule ? "Save rule" : "Create rule"}
          </Button>
        </>
      }
    >
      <div className={s.editor}>
        <div className={s.editorRow}>
          <Field label="Name" error={show("name")}>
            {(p) => (
              <input
                {...p}
                className={ui.input}
                maxLength={64}
                value={def.name}
                onChange={(e) => set({ name: e.target.value })}
              />
            )}
          </Field>
          <Field label="Order" hint="Lower runs first; the first matching rule owns a show.">
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                min={0}
                max={1000}
                value={position}
                onChange={(e) =>
                  setPosition(Math.max(0, Math.min(1000, Number(e.target.value) || 0)))
                }
              />
            )}
          </Field>
        </div>
        <Checkbox label="Enabled" checked={def.enabled} onChange={(enabled) => set({ enabled })} />

        <Fieldset legend="When a show matches">
          <label className={s.radio}>
            <input
              type="radio"
              name="action"
              checked={def.action === "propose"}
              onChange={() => set({ action: "propose" })}
            />
            <span>
              <strong>Put it on the Upcoming list</strong> for me to pick
            </span>
          </label>
          <label className={s.radio}>
            <input
              type="radio"
              name="action"
              checked={def.action === "add"}
              onChange={() => set({ action: "add" })}
            />
            <span>
              <strong>Add it to Sonarr automatically</strong> (only with a confirmed TVDB mapping,
              within the daily cap)
            </span>
          </label>
        </Fieldset>

        <Fieldset legend="Sonarr">
          <div className={s.editorRow}>
            <Field label="Instance" error={show("instance")}>
              {(p) => (
                <Select
                  {...p}
                  value={instanceId || ""}
                  onChange={(e) =>
                    setSonarr({
                      instance_id: Number(e.target.value),
                      root_folder: "",
                      quality_profile_id: 0,
                    })
                  }
                >
                  <option value="">Choose…</option>
                  {sonarrs.map((i) => (
                    <option key={i.id} value={i.id}>
                      {i.name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            <Field label="Root folder" error={show("root")}>
              {(p) => (
                <Select
                  {...p}
                  value={rootFolder}
                  onChange={(e) => setSonarr({ root_folder: e.target.value })}
                >
                  <option value="">Choose…</option>
                  {options.data?.root_folders.map((r) => (
                    <option key={r} value={r}>
                      {r}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            <Field label="Quality profile" error={show("profile")}>
              {(p) => (
                <Select
                  {...p}
                  value={profileId || ""}
                  onChange={(e) => setSonarr({ quality_profile_id: Number(e.target.value) })}
                >
                  <option value="">Choose…</option>
                  {options.data?.quality_profiles.map((q) => (
                    <option key={q.id} value={q.id}>
                      {q.name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
          </div>
          <ErrorText error={options.error} />
          <div className={s.editorRow}>
            <Field
              label="Monitor"
              hint="For new series. Sequels only get their new season monitored."
            >
              {(p) => (
                <Select
                  {...p}
                  value={def.sonarr.monitor}
                  onChange={(e) =>
                    setSonarr({ monitor: e.target.value as RuleDraft["sonarr"]["monitor"] })
                  }
                >
                  {Object.entries(MONITOR_LABEL).map(([k, l]) => (
                    <option key={k} value={k}>
                      {l}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            <Field
              label="Sonarr tags"
              hint="Comma-separated; created if missing."
              error={show("tags")}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  value={sonarrTags}
                  onChange={(e) => setSonarrTags(e.target.value)}
                />
              )}
            </Field>
          </div>
          <Checkbox
            label="Season folders"
            checked={def.sonarr.season_folder}
            onChange={(season_folder) => setSonarr({ season_folder })}
          />
          <Checkbox
            label="Search for aired episodes right after adding"
            checked={def.sonarr.search_on_add}
            onChange={(search_on_add) => setSonarr({ search_on_add })}
          />
        </Fieldset>

        <Fieldset legend="Which shows">
          <div className={s.checkRow} role="group" aria-label="Formats">
            {SERIES_FORMATS.map((f) => (
              <Checkbox
                key={f}
                label={FORMAT_LABEL[f] ?? f}
                checked={def.match.formats.includes(f)}
                onChange={() => setMatch({ formats: toggle(def.match.formats, f) as Formats })}
              />
            ))}
          </div>
          {show("formats") && <p className={ui.errorText}>{show("formats")}</p>}
          <div className={s.editorRow}>
            <Field label="Countries" hint="Empty = any. JP, CN, KR…" error={show("countries")}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  value={countries}
                  onChange={(e) => setCountries(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Minimum popularity"
              hint="AniList users with it on a list. Not applied to sequels of your shows."
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  type="number"
                  min={0}
                  max={10000000}
                  value={def.match.min_popularity}
                  onChange={(e) =>
                    setMatch({
                      min_popularity: Math.max(
                        0,
                        Math.min(10_000_000, Number(e.target.value) || 0),
                      ),
                    })
                  }
                />
              )}
            </Field>
            <Field label="Sequels">
              {(p) => (
                <Select
                  {...p}
                  value={def.match.sequels}
                  onChange={(e) =>
                    setMatch({ sequels: e.target.value as RuleDraft["match"]["sequels"] })
                  }
                >
                  <option value="library_only">
                    Only sequels of shows in Sonarr (any popularity)
                  </option>
                  <option value="filter">Treat like new shows</option>
                  <option value="skip">Never</option>
                </Select>
              )}
            </Field>
          </div>
          <div className={s.checkRow} role="group" aria-label="Exclude genres">
            <span className={ui.label}>Exclude genres</span>
            {GENRES.map((g) => (
              <Checkbox
                key={g}
                label={g}
                checked={exclude.includes(g)}
                onChange={() =>
                  setMatch({ genres: { ...def.match.genres, exclude_any: toggle(exclude, g) } })
                }
              />
            ))}
          </div>
          <div className={s.editorRow}>
            <Field
              label="Exclude tags"
              hint="AniList tags, comma-separated (e.g. Isekai)."
              error={show("lists")}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  value={tagExclude}
                  onChange={(e) => setTagExclude(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Exclude titles containing"
              hint="Comma-separated, e.g. recap, picture drama."
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  value={titleExclude}
                  onChange={(e) => setTitleExclude(e.target.value)}
                />
              )}
            </Field>
          </div>
        </Fieldset>

        {preview.data && (
          <div className={s.preview} role="status">
            <strong>
              {preview.data.counts.find((c) => c.key === "match")?.count ?? 0} of{" "}
              {preview.data.candidates} known shows match.
            </strong>
            <ul>
              {preview.data.counts
                .filter((c) => c.key !== "match")
                .map((c) => (
                  <li key={c.key}>
                    {c.count} × {reasonText(c.key)}
                  </li>
                ))}
            </ul>
            {preview.data.samples.length > 0 && (
              <p className={ui.hint}>
                e.g.{" "}
                {preview.data.samples
                  .slice(0, 5)
                  .map((x) => x.title)
                  .join(", ")}
              </p>
            )}
            {!preview.data.library_known && (
              <p className={ui.hint}>
                Sonarr hasn't been read yet, so sequels count as not in your library.
              </p>
            )}
          </div>
        )}
        <ErrorText error={preview.error} />
        <ErrorText error={save.error} />
      </div>
    </Modal>
  );
}
