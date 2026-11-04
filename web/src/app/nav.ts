/** The app's pages as the sidebar groups them; the quick-jump palette lists the same. */
export interface NavItem {
  to: string;
  label: string;
  /** One plain sentence on what the page is for, shown in Go to and on the dashboard's guide. */
  hint: string;
  /** An SVG path in a 24×24 box. */
  icon: string;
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
  dashboard: "M3 3h7v9H3zM14 3h7v5h-7zM14 12h7v9h-7zM3 16h7v5H3z",
  findings: "M4 6h16M4 12h16M4 18h16",
  library: "M4 4h16v16H4zM8 4v16M16 4v16M4 8h4M4 12h4M4 16h4M16 8h4M16 12h4M16 16h4",
  target: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8z",
  activity: "M13 2 4 14h7l-1 8 9-12h-7z",
  history: "M3 3v18h18M7 15l4-4 3 3 6-7",
  download: "M12 3v12m0 0-4-4m4 4 4-4M4 21h16",
  sparkle: "M12 3l2.1 5.9L20 11l-5.9 2.1L12 19l-2.1-5.9L4 11l5.9-2.1z",
  search: "M21 21l-4.3-4.3M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14z",
  bookmark: "M6 3h12v18l-6-4-6 4z",
  indexers: "M4 6h16M4 12h10M4 18h16M18 9l3 3-3 3",
  sync: "M21 12a9 9 0 0 1-15.5 6.2M3 12a9 9 0 0 1 15.5-6.2M18 3v4h-4M6 21v-4h4",
  bars: "M4 20h16M7 16v-5M12 16V6M17 16v-8",
  flow: "M5 4h5v5H5zM14 15h5v5h-5zM10 6.5h4a2 2 0 0 1 2 2V15M5 15h5v5H5z",
  line: "M4 20h16M4 16l4-5 4 3 4-6 4 4",
  cache:
    "M12 3c4.4 0 8 1.1 8 2.5S16.4 8 12 8 4 6.9 4 5.5 7.6 3 12 3zM4 5.5v6C4 12.9 7.6 14 12 14s8-1.1 8-2.5v-6M4 11.5v6C4 18.9 7.6 20 12 20s8-1.1 8-2.5v-6",
  filter: "M4 5h16l-6 7.5V19l-4 1.5v-8z",
  titles: "M4 5h9M9 3v2m1.5 9.5L8 11M4 17l5-8 5 8M13 21l4-9 4 9M14.5 18h5",
  server: "M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01",
  logs: "M4 4h16v16H4zM8 9l3 3-3 3M13 15h4",
  play: "M4 4h16v16H4zM10 8.5v7l6-3.5z",
  settings:
    "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z",
};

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
