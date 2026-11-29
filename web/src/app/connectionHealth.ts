import type { Instance } from "../api/queries";

export type ConnectionTone = "ok" | "warn" | "danger" | "neutral";

export interface ConnectionSummary {
  tone: ConnectionTone;
  /** One line for the sidebar: what the worst state is and how many instances it concerns. */
  text: string;
}

type Health = Pick<Instance, "enabled" | "paused_reason" | "last_sync" | "health">;

/** How one instance stands: its last sync, then the *arr's own health checks. */
export function instanceTone(inst: Health): ConnectionTone {
  if (!inst.enabled) return "neutral";
  if (inst.last_sync.ok === false || inst.health.errors > 0) return "danger";
  if (inst.paused_reason || inst.health.warnings > 0) return "warn";
  if (inst.last_sync.ok == null) return "neutral";
  return "ok";
}

/**
 * The shell's one-line answer to "can predatarr reach my Radarr and Sonarr". The worst instance
 * decides the tone; the Instances page has the detail. Disabled instances are not counted.
 */
export function connectionSummary(instances: Health[]): ConnectionSummary | null {
  const active = instances.filter((i) => i.enabled);
  if (active.length === 0) return null;
  const tones = active.map(instanceTone);
  const count = (t: ConnectionTone) => tones.filter((x) => x === t).length;
  const bad = count("danger");
  if (bad > 0) return { tone: "danger", text: `${bad} of ${active.length} need attention` };
  const warn = count("warn");
  if (warn > 0) return { tone: "warn", text: `${warn} of ${active.length} report warnings` };
  const unsynced = count("neutral");
  if (unsynced > 0) return { tone: "neutral", text: `${unsynced} not synced yet` };
  return { tone: "ok", text: active.length === 1 ? "Connected" : `All ${active.length} connected` };
}
