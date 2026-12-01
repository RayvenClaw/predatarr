/**
 * Target presets (docs/specs/target-presets.md): one or more targets as a small file with no id,
 * instance or key in it, to pass on. The server checks every entry again; what is checked here is
 * only what lets the dialog say something useful before sending.
 */
import { api, unwrap, type Schemas } from "../../api/client";
import { saveFile } from "../../lib/download";

export type PresetFile = Schemas["PresetFile"];

export const PRESET_FORMAT = "predatarr-target-preset";
export const PRESET_VERSION = 1;
/** Targets in one file, as the server takes. */
export const MAX_IN_FILE = 20;
/** The request cap of the API: a larger file cannot be sent. */
export const MAX_FILE_BYTES = 64 * 1024;

/** A name safe to put in a file name: letters, digits and dashes. */
export function slug(name: string): string {
  const s = name
    .normalize("NFKD")
    .replace(/[^A-Za-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48);
  return s || "target";
}

/** Fetches the preset of some targets (all when `ids` is empty) and hands it to the browser. */
export async function exportTargets(ids: readonly number[], name?: string) {
  const file = await unwrap(
    api.GET("/api/v1/targets/export", {
      params: { query: ids.length > 0 ? { ids: ids.join(",") } : {} },
    }),
  );
  const blob = new Blob([`${JSON.stringify(file, null, 2)}\n`], { type: "application/json" });
  saveFile(blob, name ? `predatarr-preset-${slug(name)}.json` : "predatarr-presets.json");
}

/** What a picked file holds, or why it is not a preset. */
export type Read = { file: PresetFile } | { error: string };

export function parsePreset(text: string): Read {
  let doc: unknown;
  try {
    doc = JSON.parse(text);
  } catch {
    return { error: "The file is not JSON. Choose a preset exported from predatarr." };
  }
  if (typeof doc !== "object" || doc === null) return { error: "This is not a predatarr preset." };
  const d = doc as Record<string, unknown>;
  if (d.format !== PRESET_FORMAT) return { error: "This is not a predatarr target preset." };
  if (d.version !== PRESET_VERSION) {
    return { error: "This preset was made by another version of predatarr and cannot be read." };
  }
  const targets = d.targets;
  if (!Array.isArray(targets) || targets.length === 0 || targets.length > MAX_IN_FILE) {
    return { error: `A preset holds 1 to ${MAX_IN_FILE} targets.` };
  }
  for (const t of targets) {
    const ok =
      typeof t === "object" &&
      t !== null &&
      typeof (t as { name?: unknown }).name === "string" &&
      Array.isArray((t as { accept?: unknown }).accept);
    if (!ok) return { error: "A target in the file is missing its name or what it accepts." };
  }
  return { file: doc as PresetFile };
}
