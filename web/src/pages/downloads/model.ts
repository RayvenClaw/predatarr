/** Reads the evidence an action carries. `detail` is an opaque object in the API schema. */
export interface Verdict {
  decision: string;
  improves: string[];
  blocks: string[];
  inferred: boolean;
  /** The *arr's own rules call it an upgrade, and nothing the target wants is lost. */
  arrUpgrade: boolean;
}

/** The name's episode number beside the *arr's, when the *arr stumbled over the two. */
export interface Numbering {
  name: string;
  item: string;
  known: boolean;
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
  numbering: Numbering | null;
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

function numbering(v: unknown): Numbering | null {
  const o = rec(v);
  const name = str(o.name);
  const item = str(o.item);
  return name && item ? { name, item, known: o.known === true } : null;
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
        numbering: numbering(o.numbering),
        selected: o.selected === true,
      };
    }),
  };
}

/** Why an action ended without doing its job (`ActionOut.error`). */
export const QUEUE_RESULT_LABEL: Record<string, string> = {
  no_longer_better: "The download no longer beats the current file",
  no_longer_applies: "No longer applies",
  no_longer_unimportable: "It became importable",
  gone_from_queue: "It left the queue",
  dismissal_undone: "You took the dismissal back",
  nothing_to_import: "No file of it could be imported",
  no_download_id: "The *arr gave no download id",
  instance_unreachable: "Could not reach the instance",
  instance_error: "The instance answered with an error",
  import_too_slow: "The *arr did not finish the import within six hours",
  instance_invalid_response: "The import did not change the library",
  instance_auth_failed: "The instance rejected the API key",
  internal: "Internal error",
  instance_redirected: "The instance answered with a redirect",
  instance_response_too_large: "The instance sent a response that is too large",
  unsupported_version: "The instance's version is not supported",
  request_forbidden: "The instance refused the request",
};

export const QUEUE_IMPROVE_LABEL: Record<string, string> = {
  fills_missing: "fills a missing file",
  audio_language: "has the wanted audio language",
  subtitles: "has the wanted subtitles",
  preferred_alternative: "reaches an alternative the hunt keeps searching for",
  quality: "has higher quality",
};
