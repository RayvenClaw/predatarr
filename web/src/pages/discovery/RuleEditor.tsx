import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useInstances } from "../../api/queries";
import {
  Button,
  Checkbox,
  ErrorState,
  ErrorText,
  Field,
  Modal,
  Select,
  ui,
} from "../../components/ui";
import { formatCount } from "../../lib/format";
import {
  GENRES,
  MOVIE_GENRES,
  SERIES_GENRES,
  SERIES_TYPES,
  blankMatch,
  type Catalog,
  SOURCE_MATERIAL_LABEL,
  MIN_AVAILABILITY_LABEL,
  MONITOR_LABEL,
  SERIES_FORMATS,
  FORMAT_LABEL,
  blankRule,
  reasonText,
  splitList,
  toDefinition,
  toDraft,
  type DestKind,
  type RuleDraft,
  type RuleOut,
} from "./model";
import { useArrOptions, usePreviewRule, useSaveRule } from "./queries";
import { wholeText } from "../indexers/queries";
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

/** A number field's value; blank is NaN so that it fails the whole-number checks. */
const numberOf = (text: string) => (text.trim() === "" ? NaN : Number(text));

/** The API's numbers are integers: a decimal only gets the generic "not valid" answer there. */
const wholeIn = (n: number, min: number, max: number) =>
  Number.isInteger(n) && n >= min && n <= max;

// The server's count limits (src/discover/rules.rs).
const COUNTRIES_MAX = 16;
const TAGS_MAX = 8;
const LIST_MAX = 32;
const RANK_MAX = 100;
const POPULARITY_MAX = 10_000_000;
const EPISODES_MAX = 10_000;

function listError(list: string[]): string | undefined {
  if (list.length > LIST_MAX) return `Use at most ${LIST_MAX} entries.`;
  if (list.some((t) => [...t].length > 64)) return "Entries are at most 64 characters.";
  return undefined;
}

const ARR_NAME: Record<DestKind, string> = { sonarr: "Sonarr", radarr: "Radarr" };

/** The choices at the top of a rule: what it finds and where that goes. */
const WHATS: { catalog: Catalog; kind: DestKind; label: string; note: string }[] = [
  { catalog: "anime", kind: "sonarr", label: "Anime shows", note: "from AniList, added to Sonarr" },
  { catalog: "anime", kind: "radarr", label: "Anime films", note: "from AniList, added to Radarr" },
  { catalog: "series", kind: "sonarr", label: "Series", note: "from TVmaze, added to Sonarr" },
  { catalog: "movies", kind: "radarr", label: "Movies", note: "from Wikidata, added to Radarr" },
];

const GENRES_OF: Record<Catalog, readonly string[]> = {
  anime: GENRES,
  series: SERIES_GENRES,
  movies: MOVIE_GENRES,
};

const POPULARITY_HINT: Record<Catalog, string> = {
  anime: "AniList users with it on a list. Not applied to sequels of your shows.",
  series: "TVmaze's weight, 0 – 100. Not applied to later seasons of your shows.",
  movies: "How many Wikipedias have an article about it. Most announced films have a few.",
};

/** Client-side checks mirroring the server's (it re-validates everything). */
export function ruleErrors(def: RuleDraft): Record<string, string> {
  const e: Record<string, string> = {};
  const name = def.name.trim();
  // Characters, as the server counts them: `length` counts an emoji twice.
  if (name === "" || [...name].length > 64) e.name = "Use 1–64 characters.";
  if (def.catalog === "anime" && def.kind === "sonarr" && def.match.formats.length === 0)
    e.formats = "Pick at least one format.";
  if (!wholeIn(def.match.min_popularity, 0, POPULARITY_MAX))
    e.popularity = wholeText(0, POPULARITY_MAX);
  const episodes = def.match.min_episodes;
  if (episodes != null && !wholeIn(episodes, 1, EPISODES_MAX))
    e.episodes = wholeText(1, EPISODES_MAX);
  if (def.match.countries.length > COUNTRIES_MAX)
    e.countries = `Use at most ${COUNTRIES_MAX} countries.`;
  else if (def.match.countries.some((c) => !/^[A-Z]{2}$/.test(c)))
    e.countries = "Use two-letter country codes such as JP, CN, KR.";
  const dest = def[def.kind];
  if (!dest.instance_id) e.instance = `Pick a ${ARR_NAME[def.kind]} instance.`;
  if (!dest.root_folder) e.root = "Pick a root folder.";
  if (!dest.quality_profile_id) e.profile = "Pick a quality profile.";
  if (dest.tags.length > TAGS_MAX) e.tags = `Use at most ${TAGS_MAX} tags.`;
  else if (dest.tags.some((t) => !/^[a-z0-9-]{1,32}$/.test(t)))
    e.tags = "Tags use a–z, 0–9 and hyphens only.";
  if (!wholeIn(def.match.tags.min_rank, 0, RANK_MAX)) e.rank = wholeText(0, RANK_MAX);
  const lists = listError(def.match.tags.exclude_any);
  if (lists) e.lists = lists;
  const included = listError(def.match.tags.include_any);
  if (included) e.included = included;
  const languages = listError(def.match.languages ?? []);
  if (languages) e.languages = languages;
  const titles = listError(def.match.title_exclude);
  if (titles) e.titles = titles;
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
  const [def, setDef] = useState<RuleDraft>(() => (rule ? toDraft(rule.definition) : blankRule(0)));
  const kind = def.kind;
  const arr = ARR_NAME[kind];
  const candidates = (instances.data ?? []).filter((i) => i.kind === kind);
  const [order, setOrder] = useState(String(rule?.position ?? 0));
  const [popularity, setPopularity] = useState(String(def.match.min_popularity));
  const [titleExclude, setTitleExclude] = useState(def.match.title_exclude.join(", "));
  const [tagExclude, setTagExclude] = useState(def.match.tags.exclude_any.join(", "));
  const [tagInclude, setTagInclude] = useState(def.match.tags.include_any.join(", "));
  const [tagRank, setTagRank] = useState(String(def.match.tags.min_rank));
  const [countries, setCountries] = useState(def.match.countries.join(", "));
  const [languages, setLanguages] = useState((def.match.languages ?? []).join(", "));
  const [minEpisodes, setMinEpisodes] = useState(String(def.match.min_episodes ?? ""));
  // Tags per destination, so switching between shows and movies keeps both.
  const [sonarrTags, setSonarrTags] = useState(def.sonarr.tags.join(", "));
  const [radarrTags, setRadarrTags] = useState(def.radarr.tags.join(", "));
  const [touched, setTouched] = useState(false);
  // Everything the user can change, as opened. The folder and profile a new rule takes from
  // Sonarr's options are derived below, so their arrival does not count as an edit.
  const editable = JSON.stringify([
    def,
    order,
    popularity,
    titleExclude,
    tagExclude,
    tagInclude,
    tagRank,
    countries,
    languages,
    minEpisodes,
    sonarrTags,
    radarrTags,
  ]);
  const [opened] = useState(editable);
  // A new destination defaults to the first instance of its kind and its first folder/profile,
  // derived at render. A stored rule's own destination is never filled in behind the user.
  const dest = def[kind];
  const stored = !!rule && toDraft(rule.definition).kind === kind;
  const instanceId = dest.instance_id || candidates[0]?.id || 0;
  const options = useArrOptions(kind, instanceId);
  const rootFolder = dest.root_folder || (stored ? "" : (options.data?.root_folders[0] ?? ""));
  const profileId =
    dest.quality_profile_id || (stored ? 0 : (options.data?.quality_profiles[0]?.id ?? 0));
  const tagsText = kind === "radarr" ? radarrTags : sonarrTags;
  const setTagsText = kind === "radarr" ? setRadarrTags : setSonarrTags;
  const save = useSaveRule();
  const preview = usePreviewRule();
  const formId = useId();
  const form = useRef<HTMLFormElement>(null);
  // Bumped by a save or preview the checks stopped; the errors render first, then focus moves.
  const [refused, setRefused] = useState(0);
  useEffect(() => {
    if (refused === 0) return;
    // The first field in error, or the first box of a group in error (formats). On a long,
    // scrolled form the buttons alone would seem to do nothing.
    const invalid = '[aria-invalid="true"], [data-invalid] input';
    form.current?.querySelector<HTMLElement>(invalid)?.focus();
  }, [refused]);

  const chosen = {
    instance_id: instanceId,
    root_folder: rootFolder,
    quality_profile_id: profileId,
  };
  // Text fields are parsed into the definition on every keystroke.
  const full: RuleDraft = {
    ...def,
    match: {
      ...def.match,
      title_exclude: splitList(titleExclude),
      countries: splitList(countries).map((c) => c.toUpperCase()),
      languages: splitList(languages),
      min_popularity: numberOf(popularity),
      // A movie has one episode: a minimum left from a show rule would refuse them all.
      min_episodes: kind === "radarr" || minEpisodes.trim() === "" ? null : numberOf(minEpisodes),
      tags: {
        include_any: splitList(tagInclude),
        exclude_any: splitList(tagExclude),
        min_rank: numberOf(tagRank),
      },
    },
    sonarr: { ...def.sonarr, tags: splitList(sonarrTags), ...(kind === "sonarr" ? chosen : {}) },
    radarr: { ...def.radarr, tags: splitList(radarrTags), ...(kind === "radarr" ? chosen : {}) },
  };
  const position = numberOf(order);
  const defErrors = ruleErrors(full);
  const errors = wholeIn(position, 0, 1000)
    ? defErrors
    : { ...defErrors, order: wholeText(0, 1000) };
  const show = (k: string) => (touched ? errors[k] : undefined);
  const set = (patch: Partial<RuleDraft>) => setDef((d) => ({ ...d, ...patch }));
  const setMatch = (patch: Partial<RuleDraft["match"]>) =>
    setDef((d) => ({ ...d, match: { ...d.match, ...patch } }));
  const setSonarr = (patch: Partial<RuleDraft["sonarr"]>) =>
    setDef((d) => ({ ...d, sonarr: { ...d.sonarr, ...patch } }));
  const setRadarr = (patch: Partial<RuleDraft["radarr"]>) =>
    setDef((d) => ({ ...d, radarr: { ...d.radarr, ...patch } }));
  const setDest = (patch: {
    instance_id?: number;
    root_folder?: string;
    quality_profile_id?: number;
  }) => (kind === "radarr" ? setRadarr(patch) : setSonarr(patch));
  const { genres, sources } = def.match;
  const anime = def.catalog === "anime";
  const genreList: readonly string[] = GENRES_OF[def.catalog];
  const sourceChoices: [string, string][] = anime
    ? Object.entries(SOURCE_MATERIAL_LABEL)
    : def.catalog === "series"
      ? SERIES_TYPES.map((t) => [t, t])
      : [];
  const sourceName = anime ? "source material" : "show type";
  /** A new catalog starts from its own defaults: a genre of one means nothing to the next. */
  const choose = (catalog: Catalog, nextKind: DestKind) => {
    if (catalog !== def.catalog) {
      const match = blankMatch(catalog);
      setPopularity(String(match.min_popularity));
      setCountries(match.countries.join(", "));
      setTitleExclude(match.title_exclude.join(", "));
      setMinEpisodes("");
      setTagExclude("");
      setTagInclude("");
      setLanguages("");
      set({ catalog, kind: nextKind, match });
    } else {
      set({ kind: nextKind });
    }
  };

  const submit = () => {
    setTouched(true);
    if (Object.keys(errors).length > 0) {
      setRefused((n) => n + 1);
      return;
    }
    save.mutate(
      { id: rule?.id, position, definition: toDefinition({ ...full, name: full.name.trim() }) },
      { onSuccess: () => onOpenChange(false) },
    );
  };
  // What a preview depends on: the match, and the library sequels are checked against.
  const sent = toDefinition(full);
  const previewed = (d: typeof sent) =>
    JSON.stringify([d.match, d.sonarr?.instance_id, d.radarr?.instance_id]);
  const previewStale = !!preview.variables && previewed(preview.variables) !== previewed(sent);
  // The server checks the definition before previewing it; the order does not matter there.
  const runPreview = () => {
    setTouched(true);
    if (Object.keys(defErrors).length > 0) setRefused((n) => n + 1);
    else preview.mutate(sent);
  };

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      dirty={editable !== opened}
      busy={save.isPending}
      wide
      title={rule ? `Edit “${rule.definition.name}”` : "New discovery rule"}
      description="Which upcoming anime, series or movies match, and what happens in Sonarr or Radarr."
      footer={
        <>
          <Button disabled={save.isPending} onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={runPreview} busy={preview.isPending}>
            Preview
          </Button>
          <Button type="submit" form={formId} variant="primary" busy={save.isPending}>
            {rule ? "Save rule" : "Create rule"}
          </Button>
        </>
      }
    >
      {/* A form, so Enter in a field saves, as in every other dialog. */}
      <form
        ref={form}
        id={formId}
        className={s.editor}
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <div className={s.editorRow}>
          <Field label="Name" error={show("name")}>
            {(p) => (
              <input
                {...p}
                data-autofocus
                className={ui.input}
                value={def.name}
                onChange={(e) => set({ name: e.target.value })}
              />
            )}
          </Field>
          <Field
            label="Order"
            hint="Lower runs first; the first matching rule owns a show."
            error={show("order")}
          >
            {(p) => (
              <input
                {...p}
                className={ui.input}
                type="number"
                min={0}
                max={1000}
                value={order}
                onChange={(e) => setOrder(e.target.value)}
              />
            )}
          </Field>
        </div>
        <Checkbox label="Enabled" checked={def.enabled} onChange={(enabled) => set({ enabled })} />

        <Fieldset legend="What it finds">
          {WHATS.map((what) => (
            <label key={what.label} className={s.radio}>
              <input
                type="radio"
                name="what"
                checked={def.catalog === what.catalog && kind === what.kind}
                onChange={() => choose(what.catalog, what.kind)}
              />
              <span>
                <strong>{what.label}</strong> {what.note}
              </span>
            </label>
          ))}
        </Fieldset>

        <Fieldset legend={kind === "radarr" ? "When a movie matches" : "When a show matches"}>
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
              <strong>Add it to {arr} automatically</strong> (only with a confirmed{" "}
              {kind === "radarr" ? "TMDB" : "TVDB"} mapping, within the daily cap)
            </span>
          </label>
        </Fieldset>

        <Fieldset legend={arr}>
          {instances.isError && !instances.data && (
            <ErrorState stale error={instances.error} onRetry={() => void instances.refetch()} />
          )}
          {instances.isSuccess && candidates.length === 0 && (
            <p className={ui.hint}>Add a {arr} instance first; this rule sends to it.</p>
          )}
          <div className={s.editorRow}>
            <Field label="Instance" error={show("instance")}>
              {(p) => (
                <Select
                  {...p}
                  value={instanceId || ""}
                  onChange={(e) =>
                    setDest({
                      instance_id: Number(e.target.value),
                      root_folder: "",
                      quality_profile_id: 0,
                    })
                  }
                >
                  <option value="">Choose…</option>
                  {candidates.map((i) => (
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
                  onChange={(e) => setDest({ root_folder: e.target.value })}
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
                  onChange={(e) => setDest({ quality_profile_id: Number(e.target.value) })}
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
          {kind === "sonarr" ? (
            <>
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
                      value={tagsText}
                      onChange={(e) => setTagsText(e.target.value)}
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
            </>
          ) : (
            <>
              <div className={s.editorRow}>
                <Field
                  label="Minimum availability"
                  hint="When Radarr starts looking for a release."
                >
                  {(p) => (
                    <Select
                      {...p}
                      value={def.radarr.minimum_availability}
                      onChange={(e) =>
                        setRadarr({
                          minimum_availability: e.target
                            .value as RuleDraft["radarr"]["minimum_availability"],
                        })
                      }
                    >
                      {Object.entries(MIN_AVAILABILITY_LABEL).map(([k, l]) => (
                        <option key={k} value={k}>
                          {l}
                        </option>
                      ))}
                    </Select>
                  )}
                </Field>
                <Field
                  label="Radarr tags"
                  hint="Comma-separated; created if missing."
                  error={show("tags")}
                >
                  {(p) => (
                    <input
                      {...p}
                      className={ui.input}
                      value={tagsText}
                      onChange={(e) => setTagsText(e.target.value)}
                    />
                  )}
                </Field>
              </div>
              <Checkbox
                label="Search for the movie right after adding"
                checked={def.radarr.search_on_add}
                onChange={(search_on_add) => setRadarr({ search_on_add })}
              />
            </>
          )}
        </Fieldset>

        <Fieldset legend={kind === "radarr" ? "Which movies" : "Which shows"}>
          {anime && kind === "sonarr" && (
            <div
              className={s.checkRow}
              role="group"
              aria-label="Formats"
              aria-describedby={show("formats") ? `${formId}-formats` : undefined}
              data-invalid={show("formats") ? "" : undefined}
            >
              {SERIES_FORMATS.map((f) => (
                <Checkbox
                  key={f}
                  label={FORMAT_LABEL[f] ?? f}
                  checked={def.match.formats.includes(f)}
                  onChange={() => setMatch({ formats: toggle(def.match.formats, f) as Formats })}
                />
              ))}
            </div>
          )}
          {show("formats") && (
            <p id={`${formId}-formats`} className={ui.errorText}>
              {show("formats")}
            </p>
          )}
          <div className={s.editorRow}>
            <Field
              label="Countries"
              hint={anime ? "Empty = any. JP, CN, KR…" : "Empty = any. US, GB, DE…"}
              error={show("countries")}
            >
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
              hint={POPULARITY_HINT[def.catalog]}
              error={show("popularity")}
            >
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  type="number"
                  min={0}
                  max={10000000}
                  value={popularity}
                  onChange={(e) => setPopularity(e.target.value)}
                />
              )}
            </Field>
            {kind === "sonarr" && (
              <Field
                label="Minimum episodes"
                hint="Empty = any. A show with no episode count yet passes."
                error={show("episodes")}
              >
                {(p) => (
                  <input
                    {...p}
                    className={ui.input}
                    type="number"
                    min={1}
                    max={EPISODES_MAX}
                    value={minEpisodes}
                    onChange={(e) => setMinEpisodes(e.target.value)}
                  />
                )}
              </Field>
            )}
            {def.catalog !== "movies" && (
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
                      {kind === "radarr"
                        ? "Only movies of shows in Sonarr or movies in Radarr (any popularity)"
                        : anime
                          ? "Only sequels of shows in Sonarr (any popularity)"
                          : "Only new seasons of series in Sonarr (any popularity)"}
                    </option>
                    <option value="filter">Treat like new shows</option>
                    <option value="skip">Never</option>
                  </Select>
                )}
              </Field>
            )}
          </div>
          <div className={s.checkRow} role="group" aria-label="Only these genres">
            <span className={ui.label}>Only these genres (none ticked: any)</span>
            {genreList.map((g) => (
              <Checkbox
                key={g}
                label={g}
                checked={genres.include_any.includes(g)}
                onChange={() =>
                  setMatch({ genres: { ...genres, include_any: toggle(genres.include_any, g) } })
                }
              />
            ))}
          </div>
          <div className={s.checkRow} role="group" aria-label="Exclude genres">
            <span className={ui.label}>Exclude genres</span>
            {genreList.map((g) => (
              <Checkbox
                key={g}
                label={g}
                checked={genres.exclude_any.includes(g)}
                onChange={() =>
                  setMatch({ genres: { ...genres, exclude_any: toggle(genres.exclude_any, g) } })
                }
              />
            ))}
          </div>
          {sourceChoices.length > 0 && (
            <div className={s.checkRow} role="group" aria-label={`Only this ${sourceName}`}>
              <span className={ui.label}>
                Only this {sourceName} (none ticked: any; an unknown one passes)
              </span>
              {sourceChoices.map(([value, name]) => (
                <Checkbox
                  key={value}
                  label={name}
                  checked={sources.include_any.includes(value)}
                  onChange={() =>
                    setMatch({
                      sources: { ...sources, include_any: toggle(sources.include_any, value) },
                    })
                  }
                />
              ))}
            </div>
          )}
          {sourceChoices.length > 0 && (
            <div className={s.checkRow} role="group" aria-label={`Exclude ${sourceName}`}>
              <span className={ui.label}>Exclude {sourceName}</span>
              {sourceChoices.map(([value, name]) => (
                <Checkbox
                  key={value}
                  label={name}
                  checked={sources.exclude_any.includes(value)}
                  onChange={() =>
                    setMatch({
                      sources: { ...sources, exclude_any: toggle(sources.exclude_any, value) },
                    })
                  }
                />
              ))}
            </div>
          )}
          <div className={s.editorRow}>
            {!anime && (
              <Field
                label="Languages"
                hint="Original language, comma-separated: English, German. Empty = any."
                error={show("languages")}
              >
                {(p) => (
                  <input
                    {...p}
                    className={ui.input}
                    value={languages}
                    onChange={(e) => setLanguages(e.target.value)}
                  />
                )}
              </Field>
            )}
            {anime && (
              <Field
                label="Only with these tags"
                hint="AniList tags, comma-separated. Empty = any."
                error={show("included")}
              >
                {(p) => (
                  <input
                    {...p}
                    className={ui.input}
                    value={tagInclude}
                    onChange={(e) => setTagInclude(e.target.value)}
                  />
                )}
              </Field>
            )}
            {anime && (
              <Field
                label="Lowest tag rank"
                hint="How well a tag fits a show, 0 – 100. Tags ranked lower are ignored."
                error={show("rank")}
              >
                {(p) => (
                  <input
                    {...p}
                    className={ui.input}
                    type="number"
                    min={0}
                    max={RANK_MAX}
                    value={tagRank}
                    onChange={(e) => setTagRank(e.target.value)}
                  />
                )}
              </Field>
            )}
            {anime && (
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
            )}
            <Field
              label="Exclude titles containing"
              hint="Comma-separated, e.g. recap, picture drama."
              error={show("titles")}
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
            {previewStale && <p>Changed since this preview. Preview again for current counts.</p>}
            <strong>
              {formatCount(preview.data.counts.find((c) => c.key === "match")?.count ?? 0)} of{" "}
              {formatCount(preview.data.candidates)} known {kind === "radarr" ? "titles" : "shows"}{" "}
              match.
            </strong>
            <ul>
              {preview.data.counts
                .filter((c) => c.key !== "match")
                .map((c) => (
                  <li key={c.key}>
                    {formatCount(c.count)} × {reasonText(c.key)}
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
                {arr} hasn't been read yet, so sequels count as not in your library.
              </p>
            )}
          </div>
        )}
        <ErrorText error={preview.error} />
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}
