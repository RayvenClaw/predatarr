import type { NavIconName } from "../components/icons";

/** The app's pages as the sidebar groups them; the quick-jump palette lists the same. */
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

export interface NavGroup {
  /** Empty for the group above all others, which needs no heading. */
  label: string;
  items: NavItem[];
  /**
   * Pages most people never need: folded under the group's last item until opened, or while one
   * of them is the current page.
   */
  more?: { label: string; items: NavItem[] };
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
  titles: "titles",
  server: "server",
  logs: "logs",
  play: "play",
  settings: "settings",
  plus: "plus",
} as const satisfies Record<string, NavIconName>;

/**
 * Ordered by how often a page is needed: what waits for you first, then the features one by one,
 * then the setup a new install starts with (the dashboard's guide walks through it).
 */
export const NAV_GROUPS: NavGroup[] = [
  {
    label: "",
    items: [
      {
        to: "/",
        label: "Dashboard",
        hint: "What needs you, and how each Radarr and Sonarr is doing.",
        icon: ICON.dashboard,
        end: true,
      },
      {
        to: "/library",
        label: "Library",
        hint: "Every movie and series of every Radarr and Sonarr: covers, episodes and files.",
        icon: ICON.library,
        end: false,
      },
    ],
  },
  {
    label: "Hunting for upgrades",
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
    label: "Download manager",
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
    label: "Adding titles",
    items: [
      {
        to: "/add",
        label: "Add a title",
        hint: "Search a movie or series by name and add it to Radarr or Sonarr, with its poster.",
        icon: ICON.plus,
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
    label: "Indexers",
    items: [
      {
        to: "/indexers",
        label: "Indexers",
        hint: "Your Newznab and Torznab indexers, which predatarr caches for Radarr and Sonarr.",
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
        to: "/nzb-library",
        label: "NZB library",
        hint: "Releases you saved from a stream: watch them again, download or rename them.",
        icon: ICON.bookmark,
        end: false,
      },
      {
        to: "/indexers/sync",
        label: "Index sync",
        hint: "Put your indexers into Radarr and Sonarr, pointing at predatarr.",
        icon: ICON.sync,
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
        to: "/indexers/filter",
        label: "Release filter",
        hint: "Releases removed before Radarr and Sonarr would reject them anyway.",
        icon: ICON.filter,
        end: false,
      },
    ],
    more: {
      label: "Smart indexing",
      items: [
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
        {
          to: "/indexers/cache",
          label: "Cache and health",
          hint: "The stored answers that spare your indexers repeated searches.",
          icon: ICON.cache,
          end: false,
        },
        {
          to: "/titles",
          label: "Language titles",
          hint: "English and other titles, so releases named by them are found.",
          icon: ICON.titles,
          end: false,
        },
      ],
    },
  },
  {
    label: "Setup",
    items: [
      {
        to: "/instances",
        label: "Instances",
        hint: "Connect Radarr and Sonarr, and choose what each one hunts for.",
        icon: ICON.server,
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
        to: "/settings",
        label: "Settings",
        hint: "Your account, Usenet providers and proxies, API keys, backups and the audit log.",
        icon: ICON.settings,
        end: false,
      },
      {
        to: "/streams",
        label: "Streams",
        hint: "What is playing, what ended and why, and how your Usenet providers are doing.",
        icon: ICON.play,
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

/** Every page, the folded ones included, with the group it belongs to. */
export const NAV_PAGES: (NavItem & { group: string })[] = NAV_GROUPS.flatMap((g) => [
  ...g.items.map((n) => ({ ...n, group: g.label || "Overview" })),
  ...(g.more?.items ?? []).map((n) => ({ ...n, group: g.more?.label ?? g.label })),
]);
