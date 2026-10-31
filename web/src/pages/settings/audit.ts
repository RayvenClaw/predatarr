/** The audit log's stored codes in words. The table keeps each raw code in a `title`. */
import { label } from "../../lib/format";

/** The codes `label` would word badly; it reads the others out as they are. */
const ACTION: Record<string, string> = {
  api_key_created: "API key created",
  api_key_revoked: "API key revoked",
  ai_key_created: "AI key created",
  ai_key_revoked: "AI key revoked",
  instance_exhausted_reset: "Exhausted items reset",
};

const TARGET: Record<string, string> = {
  api_key: "API key",
  ai_key: "AI key",
};

const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

export const auditAction = (code: string) => sentence(label(ACTION, code));

/** "usenet_provider:3" → "Usenet provider 3". The id stays: it is what the record names. */
export function auditTarget(target: string): string {
  const at = target.indexOf(":");
  if (at <= 0) return target;
  return `${sentence(label(TARGET, target.slice(0, at)))} ${target.slice(at + 1)}`;
}

export const auditField = (key: string) => key.replace(/_/g, " ");
