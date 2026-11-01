import { NO_VALUE } from "../../lib/format";
/** Labels and pure helpers for the discovery pages (docs/specs/anime-discovery.md). */
import type { Schemas } from "../../api/client";

export type Candidate = Schemas["CandidateOut"];
export type CandidateDetail = Schemas["CandidateDetail"];
export type DecisionState = Schemas["State"];
export type Plan = Schemas["Plan"];
export type PartialDate = Schemas["PartialDate"];
export type RuleDef = Schemas["RuleDef"];
export type RuleOut = Schemas["RuleOut"];
export type DiscoverySettings = Schemas["DiscoverySettings"];
export type Match = Schemas["Match"];
export type SonarrDest = Required<Schemas["SonarrDest"]>;
export type RadarrDest = Required<Schemas["RadarrDest"]>;
export type DestKind = "sonarr" | "radarr";
export type Catalog = Schemas["Catalog"];

/** What a rule is about, in the order the pages list them. */
export const CATALOGS: { key: Catalog; label: string; source: string }[] = [
  { key: "anime", label: "Anime", source: "AniList" },
  { key: "series", label: "Series", source: "TVmaze" },
  { key: "movies", label: "Movies", source: "Wikidata" },
];

/**
 * A rule with every server default filled in (the generated type marks them optional). Both
 * destinations are kept while editing, so switching between shows and movies loses nothing;
 * `toDefinition` sends only the one `kind` names.
 */
export interface RuleDraft {
  name: string;
  enabled: boolean;
  action: "propose" | "add";
  match: Match;
  catalog: Catalog;
  kind: DestKind;
  sonarr: SonarrDest;
  radarr: RadarrDest;
}

export const STATE_LABEL: Record<DecisionState, string> = {
  pending: "Pending",
  filtered_out: "Filtered out",
  unmapped: "Not mapped yet",
  expired: "Gave up mapping",
  skipped: "Nothing to do",
  proposed: "To review",
  approved: "Approved",
  adding: "Adding…",
  added: "Added",
  season_monitored: "Season monitored",
  rejected: "Rejected",
  failed: "Failed",
};

export const STATE_TONE: Record<
  DecisionState,
  "ok" | "warn" | "danger" | "neutral" | "info" | "outline"
> = {
  pending: "outline",
  filtered_out: "outline",
  unmapped: "warn",
  expired: "neutral",
  skipped: "neutral",
  proposed: "info",
  approved: "info",
  adding: "info",
  added: "ok",
  season_monitored: "ok",
  rejected: "neutral",
  failed: "danger",
};

/** The tabs of the Upcoming page: which decision states each shows. */
export const VIEWS = [
  { key: "proposed", label: "To review", states: ["proposed"] },
  { key: "done", label: "Added", states: ["approved", "adding", "added", "season_monitored"] },
  { key: "waiting", label: "Waiting for a mapping", states: ["unmapped", "pending"] },
  { key: "skipped", label: "Skipped", states: ["skipped", "filtered_out", "expired"] },
  { key: "rejected", label: "Rejected / failed", states: ["rejected", "failed"] },
  { key: "all", label: "All", states: [] },
] as const satisfies readonly { key: string; label: string; states: readonly DecisionState[] }[];

export type ViewKey = (typeof VIEWS)[number]["key"];

/** Why something was filtered or skipped, in words. */
export const REASON_LABEL: Record<string, string> = {
  adult: "Adult content",
  format: "Format not selected",
  country: "Country not selected",
  title_exclude: "Title excluded",
  genres: "Genre filter",
  tags: "Tag filter",
  sources: "Source material filter",
  popularity: "Below minimum popularity",
  episodes: "Too few episodes",
  sequel: "Sequels are skipped",
  sequel_not_in_library: "Sequel of a show not in Sonarr",
  language: "Language not selected",
  radarr_unavailable: "Radarr was unreachable",
  excluded_in_radarr: "Excluded in Radarr's list exclusions",
  unmonitored_in_radarr: "Movie is unmonitored in Radarr",
  already_in_radarr: "Already in Radarr",
  tmdb_not_found: "Radarr's lookup doesn't know this TMDB id",
  movie_exists: "Already added in Radarr; reset to re-plan",
  radarr_rejected: "Radarr rejected the change",
  no_rules: "No discovery rule",
  sonarr_unavailable: "Sonarr was unreachable",
  excluded_in_sonarr: "Excluded in Sonarr's import list exclusions",
  unmonitored_in_sonarr: "Series is unmonitored in Sonarr",
  already_monitored: "Already monitored in Sonarr",
  conflict: "Sources disagree on the TVDB series or TMDB movie: pick one",
  cap_reached: "Automatic add cap reached; review by hand",
  add_unknown: "The *arr didn't confirm the add; check it, then retry",
  root_folder_missing: "The rule's root folder no longer exists in the *arr",
  quality_profile_missing: "The rule's quality profile no longer exists in the *arr",
  tvdb_not_found: "Sonarr's lookup doesn't know this TVDB id",
  series_exists: "Already added in Sonarr; reset to re-plan",
  rule_deleted: "Its rule was deleted",
  unmapped: "No TVDB or TMDB mapping",
  sonarr_rejected: "Sonarr rejected the change",
  instance_unreachable: "Could not reach the instance",
  instance_error: "The instance answered with an error",
  instance_auth_failed: "The instance rejected the API key",
  instance_redirected: "The instance answered with a redirect; use the final URL",
  instance_response_too_large: "The instance sent a response that is too large",
  instance_invalid_response: "The instance sent a response predatarr does not understand",
  unsupported_version: "Unsupported version (Radarr 5+ or Sonarr 4+ required)",
  request_forbidden: "The instance refused the request",
  season_missing: "Sonarr has no such season",
  series_changed: "The series changed in Sonarr; retry",
  unexpected_diff: "Sonarr changed more than expected; check it",
  options_missing: "Internal error; retry",
  storage_failed: "Internal error; retry",
  wrong_plan: "Internal error; retry",
};

export const WARNING_TEXT: Record<string, string> = {
  series_type_mismatch: "The series is not of type anime in Sonarr; predatarr won't change that.",
};

export const FORMAT_LABEL: Record<string, string> = {
  TV: "TV",
  TV_SHORT: "TV short",
  ONA: "ONA",
  OVA: "OVA",
  SPECIAL: "Special",
  MOVIE: "Movie",
  MUSIC: "Music",
  OTHER: "Other",
};

/**
 * The discovery sources by their API key (the status's `sources`, a show's `source`), in the
 * order the Sources card lists them.
 */
export const SOURCE_LABEL: Record<string, string> = {
  anilist: "AniList",
  arm: "ARM (TVDB and TMDB mapping)",
  kometa: "Kometa Anime-IDs",
  fribb: "Fribb anime-lists",
  kitsu: "Kitsu",
  jikan: "Jikan (MyAnimeList)",
  tvmaze: "TVmaze (series)",
  wikidata: "Wikidata (movies)",
};

/** Why a source's last fetch failed (`SourceError::code`, src/discover/net.rs). */
export const SOURCE_ERROR_LABEL: Record<string, string> = {
  source_unreachable: "Unreachable",
  source_rate_limited: "Rate limited",
  source_error: "Answered with an error",
  source_response_too_large: "Answer too large",
  source_invalid_response: "Unreadable answer",
};

/** How the last check ended, when not "ok" (src/discover/service.rs). */
export const RUN_OUTCOME_LABEL: Record<string, string> = {
  partial: "incomplete",
  truncated: "cut short",
  failed: "failed",
};

/** Where a TVDB or TMDB mapping came from (`Mapping::via`, src/discover/mapping.rs). */
export const VIA_LABEL: Record<string, string> = {
  manual: "Picked by hand",
  arm: "From ARM",
  kometa: "From Kometa Anime-IDs",
  fribb: "From Fribb anime-lists",
  prequel: "From its prequel",
};

/** How sure a TVDB or TMDB mapping is (`Confidence`, src/discover/mapping.rs). */
export const CONFIDENCE_LABEL: Record<string, string> = {
  confirmed: "Confirmed",
  inferred: "Inferred",
  conflict: "Sources disagree",
  unmapped: "Unmapped",
};

/**
 * The language of a native title by the show's country of origin, for `lang`, so screen readers
 * pick the right voice. Unknown countries get none rather than a wrong one.
 */
export const NATIVE_LANG: Record<string, string> = {
  JP: "ja",
  CN: "zh-Hans",
  TW: "zh-Hant",
  KR: "ko",
};

/** TVmaze's genres, without Anime (AniList has those) and Adult (never added). */
export const SERIES_GENRES = [
  "Action",
  "Adventure",
  "Children",
  "Comedy",
  "Crime",
  "DIY",
  "Drama",
  "Espionage",
  "Family",
  "Fantasy",
  "Food",
  "History",
  "Horror",
  "Legal",
  "Medical",
  "Music",
  "Mystery",
  "Nature",
  "Romance",
  "Science-Fiction",
  "Sports",
  "Supernatural",
  "Thriller",
  "Travel",
  "War",
  "Western",
] as const;

/** What the server reduces Wikidata's film genres to. */
export const MOVIE_GENRES = [
  "Action",
  "Adventure",
  "Animation",
  "Comedy",
  "Crime",
  "Documentary",
  "Drama",
  "Family",
  "Fantasy",
  "History",
  "Horror",
  "Music",
  "Mystery",
  "Romance",
  "Science Fiction",
  "Thriller",
  "War",
  "Western",
] as const;

/** TVmaze's show types, which series rules filter on where anime rules take source material. */
export const SERIES_TYPES = [
  "Scripted",
  "Animation",
  "Reality",
  "Talk Show",
  "Documentary",
  "Game Show",
  "News",
  "Sports",
  "Variety",
  "Award Show",
  "Panel Show",
] as const;

export const SERIES_FORMATS = ["TV", "TV_SHORT", "ONA", "OVA", "SPECIAL"] as const;

/** AniList's fixed genre vocabulary (the server rejects anything else). */
export const GENRES = [
  "Action",
  "Adventure",
  "Comedy",
  "Drama",
  "Ecchi",
  "Fantasy",
  "Hentai",
  "Horror",
  "Mahou Shoujo",
  "Mecha",
  "Music",
  "Mystery",
  "Psychological",
  "Romance",
  "Sci-Fi",
  "Slice of Life",
  "Sports",
  "Supernatural",
  "Thriller",
] as const;

/** AniList's source material, by the value the server takes (it rejects anything else). */
export const SOURCE_MATERIAL_LABEL: Record<string, string> = {
  ORIGINAL: "Original",
  MANGA: "Manga",
  LIGHT_NOVEL: "Light novel",
  VISUAL_NOVEL: "Visual novel",
  VIDEO_GAME: "Video game",
  GAME: "Game",
  NOVEL: "Novel",
  WEB_NOVEL: "Web novel",
  DOUJINSHI: "Doujinshi",
  COMIC: "Comic",
  PICTURE_BOOK: "Picture book",
  ANIME: "Anime",
  LIVE_ACTION: "Live action",
  MULTIMEDIA_PROJECT: "Multimedia project",
  OTHER: "Other",
};

export const MIN_AVAILABILITY_LABEL: Record<RadarrDest["minimum_availability"], string> = {
  announced: "Announced",
  inCinemas: "In cinemas",
  released: "Released (recommended)",
};

export const MONITOR_LABEL: Record<string, string> = {
  future: "Future episodes (recommended)",
  all: "All episodes",
  firstSeason: "First season",
  latestSeason: "Latest season",
  none: "None",
};

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "12 Jan 2027", "Jan 2027", "2027" or "TBA". */
export function formatPartialDate(d: PartialDate): string {
  if (!d.year) return "TBA";
  if (!d.month) return String(d.year);
  const m = MONTHS[d.month - 1] ?? "";
  return d.day ? `${d.day} ${m} ${d.year}` : `${m} ${d.year}`;
}

/** What approving will do in Sonarr or Radarr, in words. */
export function planText(plan: Plan | null | undefined): string {
  if (!plan) return NO_VALUE;
  switch (plan.kind) {
    case "add_series":
      return `Add series (TVDB ${plan.tvdb_id})`;
    case "monitor_season":
      return `Monitor season ${plan.season}`;
    case "ensure_new_items":
      return "Monitor new seasons";
    case "add_movie":
      return `Add movie (TMDB ${plan.tmdb_id})`;
  }
}

/** Which *arr approving a plan writes to. */
export function planArr(plan: Plan | null | undefined): "Sonarr" | "Radarr" {
  return plan?.kind === "add_movie" ? "Radarr" : "Sonarr";
}

export function reasonText(code: string | null | undefined): string | undefined {
  if (!code) return undefined;
  return REASON_LABEL[code] ?? code.replace(/_/g, " ");
}

export function mappingText(m: Candidate["mapping"]): string {
  if (m?.tmdb_id != null) return `TMDB ${m.tmdb_id}`;
  if (!m || m.tvdb_id == null) return m?.confidence === "conflict" ? "Conflict" : "Unmapped";
  const season = m.season != null ? ` · S${m.season}` : "";
  return `TVDB ${m.tvdb_id}${season}`;
}

/** The largest "Seasons ahead" the server takes (src/discover/settings.rs). */
export const SEASONS_AHEAD_MAX = 4;

export interface Quarter {
  key: string;
  label: string;
  from: number;
  to: number;
}

const QUARTER_NAMES = ["Winter", "Spring", "Summer", "Fall"];

/**
 * Broadcast quarters from the current one, as start-date bounds for the API
 * (`YYYYMMDD`, unknown day/month `00`). Matches the server's window (spec §4.1).
 */
export function quarters(today: Date, count: number): Quarter[] {
  const out: Quarter[] = [];
  const q0 = Math.floor(today.getMonth() / 3);
  for (let i = 0; i < count; i++) {
    const q = q0 + i;
    const year = today.getFullYear() + Math.floor(q / 4);
    const idx = q % 4;
    const first = idx * 3 + 1;
    out.push({
      key: `${year}-${idx + 1}`,
      label: `${QUARTER_NAMES[idx]} ${year}`,
      from: year * 10000 + first * 100,
      to: year * 10000 + (first + 2) * 100 + 99,
    });
  }
  return out;
}

/** Where a rule of `catalog` starts: AniList's defaults make no sense for a drama. */
export function blankMatch(catalog: Catalog): Match {
  const shared = {
    min_episodes: null,
    genres: { include_any: [], exclude_any: [] as string[] },
    tags: { include_any: [], exclude_any: [], min_rank: 60 },
    sources: { include_any: [], exclude_any: [] },
    languages: [],
  };
  if (catalog === "anime")
    return {
      ...shared,
      formats: ["TV", "ONA"],
      countries: ["JP"],
      min_popularity: 5000,
      genres: { include_any: [], exclude_any: ["Hentai"] },
      title_exclude: ["recap"],
      sequels: "library_only",
    };
  return {
    ...shared,
    formats: catalog === "movies" ? ["MOVIE"] : ["TV"],
    countries: [],
    min_popularity: 0,
    title_exclude: [],
    sequels: catalog === "movies" ? "filter" : "library_only",
  };
}

/** A new rule pointed at `instanceId`, with the spec's defaults. */
export function blankRule(instanceId: number, rootFolder = "", profileId = 0): RuleDraft {
  return {
    name: "",
    enabled: true,
    action: "propose",
    catalog: "anime",
    kind: "sonarr",
    match: blankMatch("anime"),
    sonarr: {
      instance_id: instanceId,
      root_folder: rootFolder,
      quality_profile_id: profileId,
      tags: ["predatarr-discover"],
      monitor: "future",
      season_folder: true,
      search_on_add: false,
    },
    radarr: {
      instance_id: 0,
      root_folder: "",
      quality_profile_id: 0,
      tags: ["predatarr-discover"],
      minimum_availability: "released",
      search_on_add: false,
    },
  };
}

/** Movie rules match films only; show rules keep the formats picked for them. */
export const MOVIE_FORMATS: Match["formats"] = ["MOVIE"];

/** The definition to send: only the chosen destination, and films only for Radarr. */
export function toDefinition(d: RuleDraft): RuleDef {
  const { kind, sonarr, radarr, ...rest } = d;
  if (kind === "radarr")
    return { ...rest, match: { ...rest.match, formats: MOVIE_FORMATS }, radarr };
  return d.catalog === "series"
    ? { ...rest, match: { ...rest.match, formats: ["TV"] }, sonarr }
    : { ...rest, sonarr };
}

/** "a, b ,, c" → ["a", "b", "c"]. */
export function splitList(text: string): string[] {
  return text
    .split(",")
    .map((t) => t.trim())
    .filter((t) => t !== "");
}

/** The instance a stored rule writes to. */
export function ruleInstance(def: RuleDef): number {
  return def.radarr?.instance_id ?? def.sonarr?.instance_id ?? 0;
}

/** Fill the server's defaults into a stored rule. */
export function toDraft(def: RuleDef): RuleDraft {
  const blank = blankRule(0);
  const son = def.sonarr;
  const rad = def.radarr;
  return {
    name: def.name,
    enabled: def.enabled ?? true,
    action: def.action ?? "propose",
    catalog: def.catalog ?? "anime",
    // A movie rule's formats are fixed; switching it to shows starts from the show defaults.
    match: rad
      ? { ...(def.match ?? blank.match), formats: blank.match.formats }
      : (def.match ?? blank.match),
    kind: rad ? "radarr" : "sonarr",
    sonarr: son
      ? {
          instance_id: son.instance_id,
          root_folder: son.root_folder,
          quality_profile_id: son.quality_profile_id,
          tags: son.tags ?? blank.sonarr.tags,
          monitor: son.monitor ?? "future",
          season_folder: son.season_folder ?? true,
          search_on_add: son.search_on_add ?? false,
        }
      : blank.sonarr,
    radarr: rad
      ? {
          instance_id: rad.instance_id,
          root_folder: rad.root_folder,
          quality_profile_id: rad.quality_profile_id,
          tags: rad.tags ?? blank.radarr.tags,
          minimum_availability: rad.minimum_availability ?? "released",
          search_on_add: rad.search_on_add ?? false,
        }
      : blank.radarr,
  };
}

/** Whose page a candidate's link opens. */
export const SITE_NAME: Record<Schemas["Source"], string> = {
  anilist: "AniList",
  kitsu: "Kitsu",
  jikan: "MyAnimeList",
  tvmaze: "TVmaze",
  wikidata: "Wikidata",
};
