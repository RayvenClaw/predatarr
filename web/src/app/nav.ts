import type { NavIconName } from "../components/icons";

/** One page of the app as the sidebar lists it; the quick-jump palette lists the same. */
export interface NavItem {
  to: string;
  label: string;
  /** One plain sentence on what the page is for, shown in Go to and on the dashboard's guide. */
  hint: string;
  icon: NavIconName;
  /** Active only on this exact path (the dashboard and the indexer list). */
  end: boolean;
  /** Pages below `to` with no item of their own that light this one too, although it is `end`. */
  also?: string[];
  /** A query the link opens the page with, such as a filter. */
  search?: string;
}

/**
 * A task the user comes to do. The sidebar lists the sections; the one holding the current page
 * opens to show its pages, so the list stays short however many pages the app has.
 */
export interface NavSection {
  /** Stable id: the DOM id of its heading and the key of tests. */
  id: string;
  label: string;
  icon: NavIconName;
  /** The pages of the section, the first being where the section's own link goes. */
  items: NavItem[];
}

const ICON = {
  dashboard: "dashboard",
  findings: "findings",
  library: "library",
  target: "target",
  activity: "activity",
  history: "history",
  download: "download",
  sparkle: "sparkle",
  search: "search",
  bookmark: "bookmark",
  indexers: "indexers",
  sync: "sync",
  bars: "bars",
  flow: "flow",
  line: "line",
  cache: "cache",
  filter: "filter",
  pin: "pin",
  storage: "storage",
  film: "film",
  stuck: "stuck",
  titles: "titles",
  server: "server",
  logs: "logs",
  play: "play",
  settings: "settings",
  plus: "plus",
} as const satisfies Record<string, NavIconName>;

/**
 * Sections ordered by how often they are needed: what waits for you, your media, the hunt for
 * better files, what is downloading, finding new titles, the indexers behind it all, and last the
 * setup a new install starts with (the dashboard's guide walks through it).
 */
export const NAV_SECTIONS: NavSection[] = [
  {
    id: "home",
    label: "Dashboard",
    icon: ICON.dashboard,
    items: [
      {
        to: "/",
        label: "Dashboard",
        hint: "What needs you, and how each of your apps is doing.",
        icon: ICON.dashboard,
        end: true,
      },
    ],
  },
  {
    id: "media",
    label: "Media",
    icon: ICON.library,
    items: [
      {
        to: "/library",
        label: "Library",
        hint: "Every movie, series, artist and author of your apps: covers, episodes, albums and files.",
        icon: ICON.library,
        end: false,
      },
      {
        to: "/nzb-library",
        label: "NZB library",
        hint: "Releases you saved: download them to this server, watch them, take their files.",
        icon: ICON.bookmark,
        end: false,
      },
      {
        to: "/moments",
        label: "Moments",
        hint: "Spots you saved in videos, with your notes: jump straight back to them.",
        icon: ICON.pin,
        end: false,
      },
      {
        to: "/storage",
        label: "Storage",
        hint: "What fills your disks: the largest titles, and the space by quality and target.",
        icon: ICON.storage,
        end: false,
      },
      {
        to: "/streams",
        label: "Streams",
        hint: "What is playing, what ended and why, and how your Usenet providers are doing.",
        icon: ICON.play,
        end: false,
      },
    ],
  },
  {
    id: "upgrades",
    label: "Upgrades",
    icon: ICON.findings,
    items: [
      {
        to: "/findings",
        // What the badge counts; the page's other views are one click away.
        search: "?status=violation,missing",
        label: "Findings",
        hint: "Every movie and episode that misses its target, and why.",
        icon: ICON.findings,
        end: false,
      },
      {
        to: "/stuck",
        label: "Why stuck",
        hint: "Why findings stay open, by reason, and what helps against each.",
        icon: ICON.stuck,
        end: false,
      },
      {
        to: "/targets",
        label: "Targets",
        hint: "What a good file has: audio and subtitle languages, and quality.",
        icon: ICON.target,
        end: false,
      },
      {
        to: "/activity",
        label: "Activity",
        hint: "Each search and rescan predatarr sent, newest first.",
        icon: ICON.activity,
        end: false,
      },
      {
        to: "/history",
        label: "History",
        hint: "Charts of findings, searches and fixes over time.",
        icon: ICON.history,
        end: false,
      },
    ],
  },
  {
    id: "downloads",
    label: "Downloads",
    icon: ICON.download,
    items: [
      {
        to: "/downloads",
        label: "Downloads",
        hint: "Stuck downloads in the *arr queue, and what predatarr proposes for each.",
        icon: ICON.download,
        end: false,
      },
    ],
  },
  {
    id: "discover",
    label: "Discover",
    icon: ICON.sparkle,
    items: [
      {
        to: "/add",
        label: "Add a title",
        hint: "Search a movie or series by name and add it to Radarr or Sonarr, with its poster.",
        icon: ICON.plus,
        end: false,
      },
      {
        to: "/film-series",
        label: "Film series",
        hint: "Parts missing from the film series you have, such as the second of a trilogy.",
        icon: ICON.film,
        end: false,
      },
      {
        to: "/upcoming",
        label: "Upcoming",
        hint: "Announced titles that match your rules: pick what goes to Sonarr or Radarr.",
        icon: ICON.sparkle,
        end: false,
      },
      {
        to: "/discovery",
        label: "Discovery",
        hint: "Rules that decide which announced anime, series and films you want.",
        icon: ICON.search,
        end: false,
      },
    ],
  },
  {
    id: "indexing",
    label: "Indexing",
    icon: ICON.indexers,
    items: [
      {
        to: "/indexers",
        label: "Indexers",
        hint: "Your Newznab and Torznab indexers, which predatarr caches for your apps.",
        icon: ICON.indexers,
        end: true,
        // The Prowlarr import, the client keys and the request log are reached from the indexer list.
        also: [
          "/indexers/import",
          "/indexers/clients",
          "/indexers/requests",
          "/indexers/requests/arr/:id",
        ],
      },
      {
        to: "/indexers/search",
        label: "Manual search",
        hint: "Search every indexer at once yourself, without Radarr or Sonarr.",
        icon: ICON.search,
        end: false,
      },
      {
        to: "/indexers/sync",
        label: "Index sync",
        hint: "Put your indexers into Radarr, Sonarr and your other apps, pointing at predatarr.",
        icon: ICON.sync,
        end: false,
      },
      {
        to: "/indexers/filter",
        label: "Release filter",
        hint: "Releases removed before Radarr and Sonarr would reject them anyway.",
        icon: ICON.filter,
        end: false,
      },
      {
        to: "/titles",
        label: "Language titles",
        hint: "English and other titles, so releases named by them are found.",
        icon: ICON.titles,
        end: false,
      },
      {
        to: "/indexers/cache",
        label: "Cache and health",
        hint: "The stored answers that spare your indexers repeated searches.",
        icon: ICON.cache,
        end: false,
      },
      {
        to: "/indexers/stats",
        label: "Indexer statistics",
        hint: "Response times, failures and what the cache saved, per indexer.",
        icon: ICON.bars,
        end: false,
      },
      {
        to: "/smart-indexing",
        label: "Smart indexing flow",
        hint: "How a search passes through predatarr: cache, language titles, filter.",
        icon: ICON.flow,
        end: true,
      },
      {
        to: "/smart-indexing/stats",
        label: "Answer statistics",
        hint: "Where predatarr's answers came from and how fast they were.",
        icon: ICON.line,
        end: false,
      },
    ],
  },
  {
    id: "setup",
    label: "Setup",
    icon: ICON.settings,
    items: [
      {
        to: "/instances",
        label: "Instances",
        hint: "Connect Radarr, Sonarr, Lidarr, Readarr, Chaptarr and Whisparr, and choose what each one hunts for.",
        icon: ICON.server,
        end: false,
      },
      {
        to: "/settings",
        label: "Settings",
        hint: "Your account, Usenet providers and proxies, API keys, backups and the audit log.",
        icon: ICON.settings,
        end: false,
      },
      {
        to: "/logs",
        label: "Logs",
        hint: "predatarr's own log, live.",
        icon: ICON.logs,
        end: false,
      },
    ],
  },
];

/** Every page with the section it belongs to. */
export const NAV_PAGES: (NavItem & { group: string })[] = NAV_SECTIONS.flatMap((s) =>
  s.items.map((n) => ({ ...n, group: s.label })),
);
