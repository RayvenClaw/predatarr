import * as Dialog from "@radix-ui/react-dialog";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { useState, type ReactNode } from "react";
import { NavLink, useLocation } from "react-router";
import { Button, cx } from "../components/ui";
import { useLiveStatus } from "../lib/events";
import { loadTheme, saveTheme, type ThemePref } from "../lib/theme";
import { useLogout, type Me } from "./auth";
import s from "./Shell.module.css";

function Icon({ d }: { d: string }) {
  return (
    <svg
      className={s.navIcon}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={d} />
    </svg>
  );
}

const NAV_GROUPS = [
  {
    label: "Hunting",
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
      {
        to: "/downloads",
        label: "Downloads",
        icon: "M12 3v12m0 0-4-4m4 4 4-4M4 21h16",
        end: false,
      },
      {
        to: "/upcoming",
        label: "Upcoming",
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
      },
      {
        to: "/indexers/sync",
        label: "Index sync",
        icon: "M21 12a9 9 0 0 1-15.5 6.2M3 12a9 9 0 0 1 15.5-6.2M18 3v4h-4M6 21v-4h4",
        end: false,
      },
      {
        to: "/indexers/import",
        label: "Prowlarr import",
        icon: "M12 3v12m0 0-4-4m4 4 4-4M4 21h16",
        end: false,
      },
      {
        to: "/indexers/cache",
        label: "Cache and health",
        icon: "M12 3c4.4 0 8 1.1 8 2.5S16.4 8 12 8 4 6.9 4 5.5 7.6 3 12 3zM4 5.5v6C4 12.9 7.6 14 12 14s8-1.1 8-2.5v-6M4 11.5v6C4 18.9 7.6 20 12 20s8-1.1 8-2.5v-6",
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

function Nav({ onNavigate }: { onNavigate?: () => void }) {
  return (
    <nav aria-label="Main" className={s.groups}>
      {NAV_GROUPS.map((g) => (
        <div key={g.label} role="group" aria-labelledby={`nav-${g.label}`}>
          <p id={`nav-${g.label}`} className={s.navGroup}>
            {g.label}
          </p>
          <ul className={s.nav}>
            {g.items.map((n) => (
              <li key={n.to}>
                <NavLink
                  to={n.to}
                  end={n.end}
                  onClick={onNavigate}
                  className={({ isActive }) => cx(s.navLink, isActive && s.active)}
                >
                  <Icon d={n.icon} />
                  {n.label}
                </NavLink>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </nav>
  );
}

const THEME_LABEL: Record<ThemePref, string> = { system: "System", light: "Light", dark: "Dark" };

function ThemeMenu() {
  const [theme, setTheme] = useState<ThemePref>(loadTheme);
  return (
    <Menu.Root>
      <Menu.Trigger asChild>
        <Button variant="ghost" size="sm" aria-label={`Theme: ${THEME_LABEL[theme]}`}>
          <span aria-hidden="true">{theme === "dark" ? "☾" : theme === "light" ? "☀" : "◐"}</span>
          <span>{THEME_LABEL[theme]}</span>
        </Button>
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className={s.menu} align="end" sideOffset={4}>
          <Menu.Label className={s.menuLabel}>Theme</Menu.Label>
          <Menu.RadioGroup
            value={theme}
            onValueChange={(v) => {
              const pref = v as ThemePref;
              setTheme(pref);
              saveTheme(pref);
            }}
          >
            {(Object.keys(THEME_LABEL) as ThemePref[]).map((t) => (
              <Menu.RadioItem key={t} value={t} className={s.menuItem}>
                <Menu.ItemIndicator className={s.menuCheck}>✓</Menu.ItemIndicator>
                {THEME_LABEL[t]}
              </Menu.RadioItem>
            ))}
          </Menu.RadioGroup>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}

function LiveBadge() {
  const live = useLiveStatus();
  if (live === "off") return null;
  return (
    <span className={cx(s.live, live === "open" && s.liveOn)} role="status">
      <span aria-hidden="true">{live === "open" ? "●" : "○"}</span>
      {live === "open" ? "Live updates" : "Reconnecting…"}
    </span>
  );
}

function UserBox({ me }: { me: Me }) {
  const logout = useLogout();
  return (
    <div className={s.user}>
      <span className={s.userName}>
        <span className={s.avatar} aria-hidden="true">
          {me.name.slice(0, 1).toUpperCase()}
        </span>
        <span className={s.userLines}>
          <span className={s.userText} title={me.name}>
            <span className="visually-hidden">Signed in as </span>
            {me.name}
          </span>
          <LiveBadge />
        </span>
      </span>
      <ThemeMenu />
      {me.kind === "user" && (
        <Button variant="ghost" size="sm" onClick={() => void logout()}>
          Sign out
        </Button>
      )}
    </div>
  );
}

export function Shell({ me, children }: { me: Me; children: ReactNode }) {
  const [menuOpen, setMenuOpen] = useState(false);
  const location = useLocation();
  // Findings uses the full viewport height for its virtualized table.
  const fill = /^\/(findings|logs)/.test(location.pathname);

  return (
    <div className={s.shell}>
      <a className={s.skip} href="#main">
        Skip to content
      </a>
      <aside className={s.sidebar}>
        <p className={s.brand}>
          <span className={s.logo} aria-hidden="true">
            ◆
          </span>
          predatarr
        </p>
        <Nav />
        <UserBox me={me} />
      </aside>

      <header className={s.topbar}>
        <p className={s.brand}>
          <span className={s.logo} aria-hidden="true">
            ◆
          </span>
          predatarr
        </p>
        <Dialog.Root open={menuOpen} onOpenChange={setMenuOpen}>
          <Dialog.Trigger asChild>
            <Button variant="ghost" aria-label="Open menu">
              ☰ <span>Menu</span>
            </Button>
          </Dialog.Trigger>
          <Dialog.Portal>
            <Dialog.Overlay className={s.overlay} />
            <Dialog.Content className={s.drawer} aria-describedby={undefined}>
              <div className={s.drawerHead}>
                <Dialog.Title className={s.brand}>
                  <span className={s.logo} aria-hidden="true">
                    ◆
                  </span>
                  predatarr
                </Dialog.Title>
                <Dialog.Close asChild>
                  <Button variant="ghost" icon aria-label="Close menu">
                    ✕
                  </Button>
                </Dialog.Close>
              </div>
              <Nav onNavigate={() => setMenuOpen(false)} />
              <UserBox me={me} />
            </Dialog.Content>
          </Dialog.Portal>
        </Dialog.Root>
      </header>

      <main id="main" tabIndex={-1} className={cx(s.main, fill && s.fill)}>
        {children}
      </main>
    </div>
  );
}
