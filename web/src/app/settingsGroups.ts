/**
 * The pages of Settings, on their own so Go to lists them without loading the page's code. Each
 * description also serves Go to's search, so it names what is on the page. The cards of each page
 * are in pages/settings/index.ts.
 */
export const SETTINGS_GROUPS = [
  {
    id: "account",
    title: "Account",
    description:
      "Your password, two-factor sign-in, passkeys and the devices you are signed in on.",
  },
  {
    id: "connections",
    title: "Connections",
    description:
      "The Usenet providers predatarr reads from, the proxies it goes out through, the download clients releases are sent to, and where it sends notifications.",
  },
  {
    id: "access",
    title: "Users and keys",
    description: "Who can sign in, and the API keys for scripts and AI keys for agents.",
  },
  {
    id: "data",
    title: "Data and backups",
    description:
      "Backups and restores, how much space the database and its files take, how long records are kept and the snapshot schedule.",
  },
  {
    id: "system",
    title: "System",
    description:
      "Updates and what is new, what is running, this app on your devices, and the audit log of what changed.",
  },
] as const;

export type SettingsGroup = (typeof SETTINGS_GROUPS)[number];
