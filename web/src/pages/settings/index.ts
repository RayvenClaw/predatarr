/**
 * What each card of Settings is called, where it sits and what other names it goes by, for the
 * Settings page's overview and finder. Loaded with that page, not with the app.
 */
import { SETTINGS_GROUPS, type SettingsGroup } from "../../app/settingsGroups";

export type SettingsGroupId = SettingsGroup["id"];

export interface SettingsSection {
  group: SettingsGroupId;
  /** The card's id: its address is `/settings/<group>#settings-<id>`. */
  id: string;
  /** Its card's heading. */
  title: string;
  /** What it is for, in one sentence. */
  description: string;
  /** Other words people look for it by. */
  keywords: string;
  /** Only for local users: a proxy user or an API key has no second factor here. */
  localOnly?: boolean;
}

/** Every card of Settings, in the order of the page. */
export const SETTINGS_SECTIONS: readonly SettingsSection[] = [
  {
    group: "account",
    id: "password",
    title: "Password",
    description: "Change the password you sign in with.",
    keywords: "login credentials sign in change reset",
  },
  {
    group: "account",
    id: "two-factor",
    title: "Two-factor sign-in",
    description: "Ask for a code from an authenticator app when you sign in.",
    keywords: "2fa totp authenticator recovery codes security",
    localOnly: true,
  },
  {
    group: "account",
    id: "passkeys",
    title: "Passkeys",
    description: "Sign in with a fingerprint, a face or a security key.",
    keywords: "webauthn fido biometric security key touch id",
    localOnly: true,
  },
  {
    group: "account",
    id: "sessions",
    title: "Sessions",
    description: "The devices you are signed in on, and signing the others out.",
    keywords: "devices log out logout revoke browsers",
  },
  {
    group: "connections",
    id: "usenet",
    title: "Usenet providers",
    description:
      "The servers predatarr downloads and checks releases from: logins, connections, limits.",
    keywords:
      "nntp news server ssl tls connections speed stream cache retention completion ac3 convert",
  },
  {
    group: "connections",
    id: "proxies",
    title: "Proxies",
    description: "The proxies and VPNs predatarr goes out through for indexers and Usenet.",
    keywords: "vpn wireguard openvpn socks5 http tunnel privacy",
  },
  {
    group: "connections",
    id: "download-clients",
    title: "Download clients",
    description: "The SABnzbd and NZBGet instances a release can be sent to.",
    keywords: "sabnzbd nzbget send nzb downloader",
  },
  {
    group: "connections",
    id: "notifications",
    title: "Notifications",
    description: "Where predatarr sends word of what needs a look: ntfy, a webhook or email.",
    keywords: "alerts ntfy webhook email smtp push messages",
  },
  {
    group: "connections",
    id: "media-servers",
    title: "Media servers",
    description:
      "The Jellyfin, Emby and Plex servers told to look at a title again after a hunt replaced its file.",
    keywords: "jellyfin emby plex refresh scan library media server",
  },
  {
    group: "access",
    id: "users",
    title: "Users",
    description: "The people who can sign in to predatarr.",
    keywords: "accounts admin add remove people",
    localOnly: true,
  },
  {
    group: "access",
    id: "api-keys",
    title: "API keys",
    description: "Keys for scripts and other programs that use predatarr's API.",
    keywords: "token script automation openapi read only expire",
  },
  {
    group: "access",
    id: "ai-keys",
    title: "AI keys",
    description: "Read-only keys that let an AI agent look at predatarr and debug it.",
    keywords: "agent assistant llm claude token diagnostics",
  },
  {
    group: "data",
    id: "backup",
    title: "Backup",
    description: "Download or restore the configuration and the database.",
    keywords: "export import restore snapshot download config file",
  },
  {
    group: "data",
    id: "storage",
    title: "Storage",
    description: "How much space the database takes and how full it is.",
    keywords: "disk size space database sqlite vacuum",
  },
  {
    group: "data",
    id: "parts",
    title: "What uses the space",
    description: "Each part's size and limit, and what happens when it is full.",
    keywords: "disk size limit cache images nzb library covers full",
  },
  {
    group: "data",
    id: "retention",
    title: "Data retention",
    description: "How long each kind of record is kept before it is deleted.",
    keywords: "delete old prune history logs keep days clean",
  },
  {
    group: "data",
    id: "snapshots",
    title: "Scheduled snapshots",
    description: "Automatic database snapshots: when they are taken and how many are kept.",
    keywords: "backup schedule cron automatic keep",
  },
  {
    group: "system",
    id: "updates",
    title: "Updates",
    description: "Look for new versions of predatarr, and see what changed in this one.",
    keywords: "update upgrade new version release notes changelog what's new github",
  },
  {
    group: "system",
    id: "status",
    title: "Status",
    description: "The version, how long it has been up, the log level, background jobs and disk.",
    keywords: "version uptime log level jobs health debug",
  },
  {
    group: "system",
    id: "install",
    title: "Install as an app",
    description: "Put predatarr on this device's home screen, and trust its certificate.",
    keywords: "pwa phone mobile certificate ca trust https",
  },
  {
    group: "system",
    id: "audit",
    title: "Audit log",
    description: "Sign-ins, changes and revocations, newest first.",
    keywords: "history security who changed events",
  },
];

/** A setting that lives on a page of its own, so Settings can still lead to it. */
export interface SettingsElsewhere {
  to: string;
  title: string;
  description: string;
  keywords: string;
}

/** Configuration outside Settings: what each page decides and where to find it. */
export const SETTINGS_ELSEWHERE: readonly SettingsElsewhere[] = [
  {
    to: "/instances",
    title: "Instances",
    description: "Connect an instance, and set what each one hunts for, how often and how hard.",
    keywords:
      "radarr sonarr lidarr readarr chaptarr whisparr arr api key url hunt search limits cooldown interval connect",
  },
  {
    to: "/targets",
    title: "Targets",
    description: "What a good file has: audio and subtitle languages, and quality.",
    keywords: "language audio subtitle quality german dub rules profile",
  },
  {
    to: "/indexers",
    title: "Indexers",
    description:
      "Your Newznab and Torznab indexers: keys, limits, priority and when an account ends.",
    keywords: "newznab torznab api key rate limit priority prowlarr account",
  },
  {
    to: "/indexers/sync",
    title: "Index sync",
    description: "Put your indexers into your apps, pointing at predatarr.",
    keywords: "indexer sync radarr sonarr torznab",
  },
  {
    to: "/indexers/clients",
    title: "Client keys",
    description: "Keys for cross-seed, autobrr and other tools that search through predatarr.",
    keywords: "cross-seed autobrr token tool",
  },
  {
    to: "/indexers/filter",
    title: "Release filter",
    description: "Which releases are removed before Radarr and Sonarr would reject them anyway.",
    keywords: "filter reject release rules parser",
  },
  {
    to: "/smart-indexing",
    title: "Smart indexing",
    description: "How a search passes through predatarr: cache, language titles, filter.",
    keywords: "cache search flow answers",
  },
  {
    to: "/titles",
    title: "Language titles",
    description: "English and other titles, so releases named by them are found.",
    keywords: "aliases original title translated names",
  },
  {
    to: "/discovery",
    title: "Discovery rules",
    description: "Rules that decide which announced anime, series and films you want.",
    keywords: "anime upcoming auto add catalog anilist rules",
  },
];

const words = (s: string) =>
  s
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);

/** One result of the finder: a card on a Settings page, or a page elsewhere. */
export interface SettingsHit {
  /** Where it is. */
  to: string;
  title: string;
  description: string;
  /** Which Settings page holds it, or "Elsewhere" for another page. */
  where: string;
}

/**
 * The cards and pages that match `query`: every word of it must occur in the title, the
 * description, the keywords or the group's name. A title that starts with the query comes first,
 * then a title that contains it, then the rest in the page's order.
 */
export function findSettings(
  query: string,
  { local = true }: { local?: boolean } = {},
): SettingsHit[] {
  const want = words(query);
  if (want.length === 0) return [];
  const q = query.trim().toLowerCase();
  const scored: { hit: SettingsHit; rank: number }[] = [];
  const consider = (hit: SettingsHit, extra: string) => {
    const bag = words(`${hit.title} ${hit.description} ${extra} ${hit.where}`);
    // A typed word matches the start of any word of the entry, so "back" finds "backup".
    if (!want.every((w) => bag.some((b) => b.startsWith(w)))) return;
    const t = hit.title.toLowerCase();
    scored.push({ hit, rank: t.startsWith(q) ? 0 : t.includes(q) ? 1 : 2 });
  };
  for (const section of SETTINGS_SECTIONS) {
    if (section.localOnly && !local) continue;
    const group = SETTINGS_GROUPS.find((g) => g.id === section.group);
    consider(
      {
        to: `/settings/${section.group}#settings-${section.id}`,
        title: section.title,
        description: section.description,
        where: group?.title ?? "",
      },
      section.keywords,
    );
  }
  for (const e of SETTINGS_ELSEWHERE) {
    consider(
      { to: e.to, title: e.title, description: e.description, where: "Elsewhere" },
      e.keywords,
    );
  }
  // Stable: an equal rank keeps the order of the page.
  return scored
    .map((s, i) => ({ ...s, i }))
    .sort((a, b) => a.rank - b.rank || a.i - b.i)
    .map((s) => s.hit);
}
