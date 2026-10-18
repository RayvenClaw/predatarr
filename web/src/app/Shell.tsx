import * as Dialog from "@radix-ui/react-dialog";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { useState, type ReactNode } from "react";
import { NavLink, useLocation } from "react-router";
import { Button, cx } from "../components/ui";
import { useLiveStatus } from "../lib/events";
import { loadTheme, saveTheme, type ThemePref } from "../lib/theme";
import { useLogout, type Me } from "./auth";
import s from "./Shell.module.css";

const NAV = [
  { to: "/", label: "Dashboard", icon: "▦", end: true },
  { to: "/findings", label: "Findings", icon: "☰", end: false },
  { to: "/targets", label: "Targets", icon: "◎", end: false },
  { to: "/activity", label: "Activity", icon: "↯", end: false },
  { to: "/logs", label: "Logs", icon: "▤", end: false },
  { to: "/instances", label: "Instances", icon: "⛁", end: false },
  { to: "/upcoming", label: "Upcoming", icon: "✦", end: false },
  { to: "/discovery", label: "Discovery", icon: "⌖", end: false },
  { to: "/settings", label: "Settings", icon: "⚙", end: false },
];

function Nav({ onNavigate }: { onNavigate?: () => void }) {
  return (
    <nav aria-label="Main">
      <ul className={s.nav}>
        {NAV.map((n) => (
          <li key={n.to}>
            <NavLink
              to={n.to}
              end={n.end}
              onClick={onNavigate}
              className={({ isActive }) => cx(s.navLink, isActive && s.active)}
            >
              <span className={s.navIcon} aria-hidden="true">
                {n.icon}
              </span>
              {n.label}
            </NavLink>
          </li>
        ))}
      </ul>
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
          <span className={s.hideNarrow}>{THEME_LABEL[theme]}</span>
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
      <LiveBadge />
      <span className={s.userName} title={me.name}>
        <span className={s.avatar} aria-hidden="true">
          {me.name.slice(0, 1).toUpperCase()}
        </span>
        <span className={s.userText}>
          <span className="visually-hidden">Signed in as </span>
          {me.name}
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
                <Dialog.Title className={s.brand}>predatarr</Dialog.Title>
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
