/**
 * The pages of Settings, on their own so Go to lists them without loading the page's code. Each
 * description also serves Go to's search, so it names what is on the page.
 */
export const SETTINGS_GROUPS = [
  {
    id: "account",
    title: "Account",
    description: "Your password, two-factor sign-in and sessions.",
  },
  {
    id: "connections",
    title: "Connections",
    description:
      "The Usenet providers predatarr reads from, the proxies it goes out through, and where it sends notifications.",
  },
  {
    id: "access",
    title: "API access",
    description: "API keys for scripts and AI keys for agents.",
  },
  {
    id: "data",
    title: "Data",
    description: "Backups and restores of the database.",
  },
  {
    id: "database",
    title: "Database",
    description:
      "How much space the database and its files take, what uses it, each part's limit and what happens when it is full, how long records are kept, and the snapshot schedule.",
  },
  {
    id: "system",
    title: "System",
    description: "This app on your devices, and the audit log of what changed.",
  },
] as const;

export type SettingsGroup = (typeof SETTINGS_GROUPS)[number];
