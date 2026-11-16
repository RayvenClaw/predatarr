/**
 * What a stored NZB's release name already says, read in the browser for the filters of "Search all
 * NZBs". Names are never sent anywhere to be searched, so nothing here costs a request.
 */
export type Facts = { resolution?: string; source?: string; codec?: string };

const RESOLUTIONS: [RegExp, string][] = [
  [/(?:^|[^a-z0-9])(?:2160p|4k|uhd)(?![a-z0-9])/i, "2160p"],
  [/(?:^|[^a-z0-9])1080[pi](?![a-z0-9])/i, "1080p"],
  [/(?:^|[^a-z0-9])720p(?![a-z0-9])/i, "720p"],
  [/(?:^|[^a-z0-9])(?:576|480)[pi](?![a-z0-9])/i, "SD"],
];

const SOURCES: [RegExp, string][] = [
  [/(?:^|[^a-z0-9])(?:remux)(?![a-z0-9])/i, "Remux"],
  [/(?:^|[^a-z0-9])(?:blu-?ray|bdrip|brrip|bd)(?![a-z0-9])/i, "BluRay"],
  [/(?:^|[^a-z0-9])web[ .-]?dl(?![a-z0-9])/i, "WEB-DL"],
  [/(?:^|[^a-z0-9])web[ .-]?rip(?![a-z0-9])/i, "WEBRip"],
  [/(?:^|[^a-z0-9])web(?![a-z0-9])/i, "WEB-DL"],
  [/(?:^|[^a-z0-9])(?:hdtv|pdtv|dsr)(?![a-z0-9])/i, "HDTV"],
  [/(?:^|[^a-z0-9])(?:dvd(?:rip|r)?)(?![a-z0-9])/i, "DVD"],
];

const CODECS: [RegExp, string][] = [
  [/(?:^|[^a-z0-9])(?:x265|h[ .]?265|hevc)(?![a-z0-9])/i, "HEVC"],
  [/(?:^|[^a-z0-9])(?:x264|h[ .]?264|avc)(?![a-z0-9])/i, "H.264"],
  [/(?:^|[^a-z0-9])av1(?![a-z0-9])/i, "AV1"],
  [/(?:^|[^a-z0-9])(?:xvid|divx)(?![a-z0-9])/i, "XviD"],
];

const first = (name: string, rules: [RegExp, string][]): string | undefined =>
  rules.find(([re]) => re.test(name))?.[1];

export function factsOf(name: string): Facts {
  return {
    resolution: first(name, RESOLUTIONS),
    source: first(name, SOURCES),
    codec: first(name, CODECS),
  };
}

/** Size steps, in bytes, for the size filter. */
export const SIZES = [
  { id: "s1", label: "Under 1 GB", min: 0, max: 1e9 },
  { id: "s2", label: "1 to 5 GB", min: 1e9, max: 5e9 },
  { id: "s3", label: "5 to 20 GB", min: 5e9, max: 20e9 },
  { id: "s4", label: "20 to 50 GB", min: 20e9, max: 50e9 },
  { id: "s5", label: "Over 50 GB", min: 50e9, max: Infinity },
] as const;

export type SizeId = (typeof SIZES)[number]["id"];

export function inSize(bytes: number, id: SizeId | ""): boolean {
  const r = SIZES.find((s) => s.id === id);
  return !r || (bytes >= r.min && bytes < r.max);
}

/** The distinct values found, in the order of `order` (then any others by name). */
export function present(
  values: (string | null | undefined)[],
  order: readonly string[] = [],
): string[] {
  const set = new Set(values.filter((v): v is string => !!v));
  const rank = (v: string) => (order.includes(v) ? order.indexOf(v) : order.length);
  return [...set].sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}

export const RESOLUTION_ORDER = ["2160p", "1080p", "720p", "SD"] as const;
export const SOURCE_ORDER = ["Remux", "BluRay", "WEB-DL", "WEBRip", "HDTV", "DVD"] as const;
export const CODEC_ORDER = ["HEVC", "H.264", "AV1", "XviD"] as const;
