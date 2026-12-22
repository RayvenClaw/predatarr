/** Why a finding is still open, in words, and what helps (SPEC §7.12.1). */
import { BLOCKED_LABEL } from "../../lib/format";

/** The one action a title gets for a cause. */
export type Help = "retry" | "language" | "ignore" | "hunt" | "preflight" | "dubs" | "settings";

const CAUSES: Record<string, { label: string; text: string; help?: Help }> = {
  looping: {
    label: "Upgrade loop",
    text: "Imported again and again without fixing it, so predatarr stopped searching. If the files do not say which language their audio is, say it here; else look at the group and try again.",
    help: "retry",
  },
  given_up: {
    label: "Given up",
    text: "Every attempt was used up. It is tried again after a while, or now.",
    help: "retry",
  },
  untagged_audio: {
    label: "Audio without a language",
    text: "The file has audio, but nothing says which language it is. Say it once for the whole series or movie.",
    help: "language",
  },
  no_release: {
    label: "No usable release",
    text: "A release check found nothing the *arr could use. Hunts skip these until the check is out of date.",
    help: "ignore",
  },
  long_shot: {
    label: "Long shot",
    text: "Searches for titles like these rarely bring a fix, so they share a small part of the day's searches. Ignore what you do not mind keeping as it is.",
    help: "ignore",
  },
  not_hunted: {
    label: "Not hunted",
    text: "Hunting is off for the instance, or this kind of problem is only reported.",
    help: "settings",
  },
  waiting: {
    label: "Waiting for its next search",
    text: "Searched not long ago. The wait grows with every search that finds nothing.",
    help: "hunt",
  },
  due: { label: "Next in line", text: "Searched in one of the next cycles.", help: "hunt" },
  in_progress: { label: "In progress", text: "Being searched or downloaded right now." },
  no_dub: {
    label: BLOCKED_LABEL.no_dub ?? "No dub",
    text: "No indexer has ever listed one. A single release ends this by itself; the title's page shows what is known per season.",
    help: "dubs",
  },
};

export function causeOf(cause: string): { label: string; text: string; help?: Help } {
  return (
    (Object.hasOwn(CAUSES, cause) ? CAUSES[cause] : undefined) ?? {
      label: BLOCKED_LABEL[cause] ?? cause,
      text: "A setting in the *arr stops every fix. The instance's Preflight tab shows which, and what to change.",
      help: "preflight",
    }
  );
}
