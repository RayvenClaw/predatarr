// Builds plausible JSON answers from the OpenAPI document, so a real browser can render every
// screen without a server. Overrides (see harness.ts) replace what the screens need exact.
import { readFileSync } from "node:fs";

type Schema = Record<string, unknown>;
const doc = JSON.parse(
  readFileSync(process.env.OPENAPI ?? new URL("../src/api/openapi.json", import.meta.url), "utf8"),
) as {
  paths: Record<string, Record<string, Schema>>;
  components: { schemas: Record<string, Schema> };
};

export const NOW = 1_800_000_000;

const LONG = [
  "The Quick Brown Fox Jumps Over The Lazy Dog 2020 1080p BluRay x264 GERMAN DL-GROUP",
  "Serie.Name.S01E02.German.DL.1080p.WEB.h264-TEAMX",
  "Ein sehr langer deutscher Filmtitel mit Umlauten äöü und Sonderzeichen",
  "Short",
];

let hard = false;
/** From here on, names and texts are one unbroken word, longer than a phone is wide. */
export function hardStrings(on: boolean) {
  hard = on;
}
let counts: number | null = null;
/** From here on, every number that is no id, time or size is `n`: with 1, its words must be singular. */
export function countsAre(n: number | null) {
  counts = n;
}
const UNBROKEN =
  "Ein.Sehr.Langer_Filmtitel.2026.German.DL.2160p.UHD.BluRay.x265-ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZ";

/** A value for a string field, picked by its name and its description (backticked words are enum values). */
function str(name: string, s: Schema, i: number): string {
  const desc = typeof s.description === "string" ? s.description : "";
  const ticks = [...desc.matchAll(/`([a-z][a-z0-9_-]*)`/g)].map((m) => m[1]!);
  if (ticks.length >= 2) return ticks[i % ticks.length]!;
  if (hard && !/lang|status|state|kind|id$|key|token|hash|date|day|codec/.test(name))
    return /url|link|href/.test(name) ? `https://example.test/${UNBROKEN}` : UNBROKEN;
  if (/url|link|href/.test(name)) return `https://example.test/${name}/${i}`;
  if (/^(name|label|instance_name|indexer_name|folder_name)$|_name$/.test(name))
    return ["Radarr", "Sonarr 4K", "Anime"][i % 3]!;
  if (/^(title|release|summary|series_title|episode_title)$|_title$/.test(name))
    return LONG[i % LONG.length]!;
  if (/message|detail|reason|note|hint|text|description/.test(name))
    return "A sentence that explains what happened, long enough to wrap onto a second line on a phone.";
  if (/lang/.test(name)) return ["de", "en", "ja"][i % 3]!;
  if (/status|state/.test(name)) return ["ok", "violation", "missing"][i % 3]!;
  if (/kind/.test(name)) return ["language", "quality", "subtitle"][i % 3]!;
  if (/quality/.test(name)) return ["Bluray-1080p", "WEBDL-720p"][i % 2]!;
  if (/codec/.test(name)) return "h264";
  if (/id$|key|token|hash/.test(name)) return `id-${name}-${i}`;
  if (/date|day/.test(name)) return "2026-11-01";
  return `${name} ${i + 1}`;
}

function resolve(s: Schema | undefined): Schema {
  let cur: Schema = s ?? {};
  for (let n = 0; n < 8; n++) {
    const ref = cur.$ref as string | undefined;
    if (ref) {
      cur = doc.components.schemas[ref.split("/").pop()!] ?? {};
      continue;
    }
    const alt = (cur.oneOf ?? cur.anyOf) as Schema[] | undefined;
    if (alt) {
      cur = alt.find((a) => a.type !== "null") ?? alt[0]!;
      continue;
    }
    const all = cur.allOf as Schema[] | undefined;
    if (all) {
      const parts = all.map(resolve);
      cur = Object.assign({}, ...parts, {
        description: cur.description,
        properties: Object.assign({}, ...parts.map((p) => p.properties ?? {})),
      });
      continue;
    }
    break;
  }
  return cur;
}

export function synth(
  schema: Schema | undefined,
  name = "",
  i = 0,
  depth = 0,
  seen: string[] = [],
): unknown {
  const ref = schema?.$ref as string | undefined;
  if (ref) {
    if (seen.filter((r) => r === ref).length >= 2) return null;
    seen = [...seen, ref];
  }
  const s = resolve(schema);
  let t = s.type;
  if (Array.isArray(t)) t = t.find((x) => x !== "null");
  if (s.enum)
    return (s.enum as unknown[]).filter((x) => x !== null)[i % (s.enum as unknown[]).length];
  if (t === "object" || s.properties) {
    if (depth > 9) return {};
    const out: Record<string, unknown> = {};
    const props = (s.properties ?? {}) as Record<string, Schema>;
    // A page's cursor is null: a synthesized one always pointed at one more page, and a list that
    // loads the next page by itself (Findings) then asked for it without end.
    for (const [k, v] of Object.entries(props))
      out[k] = /cursor$/.test(k) ? null : synth(v, k, i, depth + 1, seen);
    if (
      s.additionalProperties &&
      typeof s.additionalProperties === "object" &&
      !Object.keys(props).length
    )
      out["a"] = synth(s.additionalProperties as Schema, "a", i, depth + 1, seen);
    return out;
  }
  if (t === "array") {
    if (depth > 7) return [];
    return [0, 1, 2].map((j) => synth(s.items as Schema, name, j, depth + 1, seen));
  }
  if (t === "integer" || t === "number") {
    if (/_at$|^ts$|_until$|_from$|^until$|^since$/.test(name)) return NOW - 3600 * (i + 1);
    if (name === "parent_id") return null;
    if (/^id$|_id$/.test(name)) return 1 + (i % 2);
    if (/bytes|size/.test(name)) return 1_500_000_000 + i * 700_000_000;
    if (counts !== null) return counts;
    if (/count|total|n$/.test(name)) return 3 + i;
    if (/percent|progress/.test(name)) return 40 + i * 20;
    return 5 + i;
  }
  if (t === "boolean") return i % 2 === 0;
  if (t === "string") {
    if (s.format === "date-time") return new Date((NOW - 3600 * i) * 1000).toISOString();
    return str(name, s, i);
  }
  return null;
}

function normal(p: string) {
  return p.replace(/^\/api\/v1/, "");
}

/** The response schema of an operation, or undefined. */
export function responseOf(
  method: string,
  path: string,
): { found: boolean; schema?: Schema; status: number } {
  for (const [tmpl, ops] of Object.entries(doc.paths)) {
    const re = new RegExp("^" + normal(tmpl).replace(/\{\w+\}/g, "[^/]+") + "$");
    if (!re.test(path)) continue;
    const op = ops[method.toLowerCase()] as { responses?: Record<string, Schema> } | undefined;
    if (!op) continue;
    const codes = Object.keys(op.responses ?? {}).filter((c) => /^2/.test(c));
    const code = codes[0] ?? "200";
    const r = (op.responses ?? {})[code] as
      | { content?: Record<string, { schema?: Schema }> }
      | undefined;
    return { found: true, schema: r?.content?.["application/json"]?.schema, status: Number(code) };
  }
  return { found: false, status: 404 };
}

/** The synthesized answer of an operation, to patch in an override. */
export function fake<T = any>(method: string, path: string): T {
  const r = responseOf(method, path);
  return synth(r.schema, path.split("/").pop() ?? "") as T;
}
