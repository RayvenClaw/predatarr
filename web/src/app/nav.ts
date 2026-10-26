/** The app's pages as the sidebar groups them; the quick-jump palette lists the same. */
export interface NavItem {
  to: string;
  label: string;
  /** An SVG path in a 24×24 box. */
  icon: string;
  /** Active only on this exact path (the dashboard and the indexer list). */
  end: boolean;
  /** Pages below `to` with no item of their own that light this one too, although it is `end`. */
  also?: string[];
}

export const NAV_GROUPS: { label: string; items: NavItem[] }[] = [
  {
    label: "Hunting for upgrades",
    items: [
      {
        to: "/",
        label: "Dashboard",
        icon: "M3 3h7v9H3zM14 3h7v5h-7zM14 12h7v9h-7zM3 16h7v5H3z",
        end: true,
      },
      { to: "/findings", label: "Findings", icon: "M4 6h16M4 12h16M4 18h16", end: false },
      {
        to: "/targets",
        label: "Targets",
        icon: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8z",
        end: false,
      },
      { to: "/activity", label: "Activity", icon: "M13 2 4 14h7l-1 8 9-12h-7z", end: false },
      { to: "/history", label: "History", icon: "M3 3v18h18M7 15l4-4 3 3 6-7", end: false },
    ],
  },
  {
    label: "Download manager",
    items: [
      {
        to: "/downloads",
        label: "Downloads",
        icon: "M12 3v12m0 0-4-4m4 4 4-4M4 21h16",
        end: false,
      },
    ],
  },
  {
    label: "Adding anime",
    items: [
      {
        to: "/upcoming",
        label: "Upcoming anime",
        icon: "M12 3l2.1 5.9L20 11l-5.9 2.1L12 19l-2.1-5.9L4 11l5.9-2.1z",
        end: false,
      },
      {
        to: "/discovery",
        label: "Discovery",
        icon: "M21 21l-4.3-4.3M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14z",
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
        icon: "M4 6h16M4 12h10M4 18h16M18 9l3 3-3 3",
        end: true,
        // The Prowlarr import and the request log are reached from the indexer list.
        also: ["/indexers/import", "/indexers/requests", "/indexers/requests/arr/:id"],
      },
      {
        to: "/indexers/sync",
        label: "Index sync",
        icon: "M21 12a9 9 0 0 1-15.5 6.2M3 12a9 9 0 0 1 15.5-6.2M18 3v4h-4M6 21v-4h4",
        end: false,
      },
      {
        to: "/indexers/stats",
        label: "Indexer statistics",
        icon: "M4 20h16M7 16v-5M12 16V6M17 16v-8",
        end: false,
      },
    ],
  },
  {
    label: "Smart indexing",
    items: [
      {
        to: "/smart-indexing",
        label: "Smart indexing flow",
        icon: "M5 4h5v5H5zM14 15h5v5h-5zM10 6.5h4a2 2 0 0 1 2 2V15M5 15h5v5H5z",
        end: true,
      },
      {
        to: "/smart-indexing/stats",
        label: "Answer statistics",
        icon: "M4 20h16M4 16l4-5 4 3 4-6 4 4",
        end: false,
      },
      {
        to: "/indexers/cache",
        label: "Cache and health",
        icon: "M12 3c4.4 0 8 1.1 8 2.5S16.4 8 12 8 4 6.9 4 5.5 7.6 3 12 3zM4 5.5v6C4 12.9 7.6 14 12 14s8-1.1 8-2.5v-6M4 11.5v6C4 18.9 7.6 20 12 20s8-1.1 8-2.5v-6",
        end: false,
      },
      {
        to: "/indexers/filter",
        label: "Release filter",
        icon: "M4 5h16l-6 7.5V19l-4 1.5v-8z",
        end: false,
      },
      {
        to: "/titles",
        label: "Language titles",
        icon: "M4 5h9M9 3v2m1.5 9.5L8 11M4 17l5-8 5 8M13 21l4-9 4 9M14.5 18h5",
        end: false,
      },
    ],
  },
  {
    label: "System",
    items: [
      {
        to: "/instances",
        label: "Instances",
        icon: "M12 8c4.4 0 8-1.3 8-3s-3.6-3-8-3-8 1.3-8 3 3.6 3 8 3zM4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3",
        end: false,
      },
      { to: "/logs", label: "Logs", icon: "M4 4h16v16H4zM8 9l3 3-3 3M13 15h4", end: false },
      {
        to: "/settings",
        label: "Settings",
        icon: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z",
        end: false,
      },
    ],
  },
];
