/** Reads the evidence an action carries. `detail` is an opaque object in the API schema. */
export interface Verdict {
  decision: string;
  improves: string[];
  blocks: string[];
  inferred: boolean;
  /** The *arr's own rules call it an upgrade, and nothing the target wants is lost. */
  arrUpgrade: boolean;
}

export interface FileEvidence {
  name: string;
  quality: string;
  languages: string[];
  size: number;
  customFormatScore: number | null;
  items: string[];
  rejections: string[];
  verdict: Verdict | null;
  skip: string | null;
  selected: boolean;
}

export interface Evidence {
  status: string;
  messages: string[];
  client: string | null;
  waitedSecs: number | null;
  files: FileEvidence[];
}

const rec = (v: unknown): Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
const strs = (v: unknown): string[] =>
  Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
const str = (v: unknown): string | null => (typeof v === "string" ? v : null);
const num = (v: unknown): number | null => (typeof v === "number" ? v : null);

function verdict(v: unknown): Verdict | null {
  const o = rec(v);
  const decision = str(o.decision);
  if (!decision) return null;
  return {
    decision,
    improves: strs(o.improves),
    blocks: strs(o.blocks),
    inferred: o.inferred === true,
    arrUpgrade: o.arr_upgrade === true,
  };
}

export function readEvidence(detail: unknown): Evidence {
  const d = rec(detail);
  const files = Array.isArray(d.files) ? d.files : [];
  return {
    status: str(d.status) ?? "",
    messages: strs(d.messages),
    client: str(d.client),
    waitedSecs: num(d.waited_secs),
    files: files.map((f) => {
      const o = rec(f);
      return {
        name: str(o.name) ?? "",
        quality: str(o.quality) ?? "",
        languages: strs(o.languages),
        size: num(o.size) ?? 0,
        customFormatScore: num(o.custom_format_score),
        items: strs(o.items),
        rejections: strs(o.rejections),
        verdict: verdict(o.verdict),
        skip: str(o.skip),
        selected: o.selected === true,
      };
    }),
  };
}
