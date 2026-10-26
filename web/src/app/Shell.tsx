import {
  useCallback,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { matchPath, NavLink, useLocation, useNavigationType } from "react-router";
import { Menu, MenuItem, MenuLabel } from "../components/Menu";
import { Button, cx, Dialog, ui } from "../components/ui";
import { useLiveStatus } from "../lib/events";
import { saveTheme, useThemePref, type ThemePref } from "../lib/theme";
import { formatCount } from "../lib/format";
import { useLogout, type Me } from "./auth";
import { NAV_GROUPS, type NavGroup, type NavItem } from "./nav";
import { useNavCounts, type NavCounts } from "./navCounts";
import { QuickJump, shortcutLabel, usePageSearchShortcut, useQuickJumpShortcut } from "./QuickJump";
import qj from "./QuickJump.module.css";

const SEARCH_ICON = "M21 21l-4.3-4.3M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14z";

function JumpButton({ onOpen }: { onOpen: () => void }) {
  return (
    <button type="button" className={qj.trigger} onClick={onOpen}>
      <svg
        className={qj.triggerIcon}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        aria-hidden="true"
      >
        <path d={SEARCH_ICON} />
      </svg>
      Go to…
      <kbd className={qj.shortcut} aria-hidden="true">
        {shortcutLabel()}
      </kbd>
    </button>
  );
}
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

/** Which badge a route carries, and what its number means to a screen reader. */
const BADGES: Record<string, [keyof NavCounts, string]> = {
  "/findings": ["findings", "need attention"],
  "/downloads": ["downloads", "waiting for your decision"],
  "/upcoming": ["upcoming", "to review"],
};

function Badge({ to, counts }: { to: string; counts: NavCounts }) {
  const badge = BADGES[to];
  const count = badge ? counts[badge[0]] : undefined;
  if (!badge || !count) return null;
  // One spoken string: accessible-name joins drop the spaces at element edges.
  return (
    <>
      <span className="visually-hidden">{`, ${formatCount(count)} ${badge[1]}`}</span>
      <span className={s.navCount} aria-hidden="true">
        {count > 999 ? "999+" : formatCount(count)}
      </span>
    </>
  );
}

/** A DOM id for a group heading; a space would split `aria-labelledby` into two references. */
const navGroupId = (label: string) => `nav-${label.replace(/\s+/g, "-")}`;

const MORE_KEY = "predatarr.nav.open";

/** Which folded sections the user opened, kept across visits. */
function readOpen(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(MORE_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function saveOpen(open: string[]) {
  try {
    localStorage.setItem(MORE_KEY, JSON.stringify(open));
  } catch {
    // Private mode or blocked storage: the section just starts folded next time.
  }
}

function NavLinks({
  items,
  counts,
  onNavigate,
  id,
  nested = false,
}: {
  items: NavItem[];
  counts: NavCounts;
  onNavigate?: () => void;
  id?: string;
  /** Folded pages under a group's "more" button, indented below it. */
  nested?: boolean;
}) {
  const { pathname } = useLocation();
  // On one of its `also` pages an `end` item matches below its path, so NavLink marks it current
  // (class and aria-current) as on its own page.
  const end = (n: NavItem) => n.end && !n.also?.some((p) => matchPath(p, pathname));
  return (
    <ul className={cx(s.nav, nested && s.nested)} id={id}>
      {items.map((n) => (
        <li key={n.to}>
          <NavLink
            to={n.to + (n.search ?? "")}
            end={end(n)}
            onClick={onNavigate}
            className={({ isActive }) => cx(s.navLink, isActive && s.active)}
          >
            <Icon d={n.icon} />
            {n.label}
            <Badge to={n.to} counts={counts} />
          </NavLink>
        </li>
      ))}
    </ul>
  );
}

/** A group's rarely needed pages, behind one button; open while one of them is the current page. */
function MoreLinks({
  more,
  counts,
  onNavigate,
}: {
  more: NonNullable<NavGroup["more"]>;
  counts: NavCounts;
  onNavigate?: () => void;
}) {
  const { pathname } = useLocation();
  const listId = useId();
  const [opened, setOpened] = useState(() => readOpen().includes(more.label));
  const here = more.items.some((n) => matchPath({ path: n.to, end: n.end }, pathname));
  const open = opened || here;
  const toggle = () => {
    const next = !open;
    setOpened(next);
    const rest = readOpen().filter((l) => l !== more.label);
    saveOpen(next ? [...rest, more.label] : rest);
  };
  return (
    <>
      <button
        type="button"
        className={s.moreToggle}
        aria-expanded={open}
        aria-controls={listId}
        // While a page in it is open, closing it would hide where you are.
        disabled={here}
        onClick={toggle}
      >
        <svg
          className={cx(s.chevron, open && s.chevronOpen)}
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="m9 6 6 6-6 6" />
        </svg>
        {more.label}
        {!open && <span className={s.moreCount}>{more.items.length}</span>}
      </button>
      {open && (
        <NavLinks nested id={listId} items={more.items} counts={counts} onNavigate={onNavigate} />
      )}
    </>
  );
}

function Nav({ onNavigate }: { onNavigate?: () => void }) {
  const counts = useNavCounts();
  return (
    <nav aria-label="Main" className={s.groups}>
      {NAV_GROUPS.map((g) =>
        g.label ? (
          <div key={g.label} role="group" aria-labelledby={navGroupId(g.label)}>
            <p id={navGroupId(g.label)} className={s.navGroup}>
              {g.label}
            </p>
            <NavLinks items={g.items} counts={counts} onNavigate={onNavigate} />
            {g.more && <MoreLinks more={g.more} counts={counts} onNavigate={onNavigate} />}
          </div>
        ) : (
          <NavLinks key="top" items={g.items} counts={counts} onNavigate={onNavigate} />
        ),
      )}
    </nav>
  );
}

const THEME_LABEL: Record<ThemePref, string> = { system: "System", light: "Light", dark: "Dark" };

function ThemeMenu() {
  const theme = useThemePref();
  return (
    <Menu
      align="end"
      button={{
        variant: "ghost",
        size: "sm",
        "aria-label": `Theme: ${THEME_LABEL[theme]}`,
        children: (
          <>
            <span aria-hidden="true">{theme === "dark" ? "☾" : theme === "light" ? "☀" : "◐"}</span>
            <span>{THEME_LABEL[theme]}</span>
          </>
        ),
      }}
    >
      <MenuLabel>Theme</MenuLabel>
      {(Object.keys(THEME_LABEL) as ThemePref[]).map((t) => (
        <MenuItem key={t} type="radio" checked={t === theme} onSelect={() => saveTheme(t)}>
          {THEME_LABEL[t]}
        </MenuItem>
      ))}
    </Menu>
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
  const [signingOut, setSigningOut] = useState(false);
  const [failed, setFailed] = useState(false);

  async function signOut() {
    setSigningOut(true);
    setFailed(false);
    try {
      await logout();
    } catch {
      // The session may still be valid: stay signed in and say so.
      setFailed(true);
      setSigningOut(false);
    }
  }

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
        <Button variant="ghost" size="sm" busy={signingOut} onClick={() => void signOut()}>
          Sign out
        </Button>
      )}
      {failed && (
        <p role="alert" className={cx(ui.errorText, s.userError)}>
          Could not sign out. Check the connection and try again.
        </p>
      )}
    </div>
  );
}

/**
 * `<base href>` turns "#main" into the app's root address, so following the link would load
 * the dashboard. Focus the page's main region instead.
 */
function skipToMain(e: MouseEvent<HTMLAnchorElement>) {
  const main = document.getElementById("main");
  if (!main) return;
  e.preventDefault();
  main.focus();
  main.scrollIntoView();
}

/**
 * The router keeps the window's scroll offset and the focus across pages. A move to another page
 * (a link, Go to) starts it at the top and, unless focus is already in the page, focuses its main
 * region, so a screen reader announces the change. Filters and ?item= keep the path and are left
 * alone, as are Back (POP) and redirects such as "new target" becoming its saved page (REPLACE).
 */
function usePageStart(path: string) {
  const navType = useNavigationType();
  const shown = useRef(path);
  useLayoutEffect(() => {
    if (path === shown.current) return;
    shown.current = path;
    if (navType !== "PUSH") return;
    window.scrollTo(0, 0);
    // After the deferred focus restore of a dialog that the navigation closed (drawer, Go to).
    // Not cancelled on a re-run: the page may replace its query right away (a filter's default).
    setTimeout(() => {
      const main = document.getElementById("main");
      if (main && !main.contains(document.activeElement)) main.focus({ preventScroll: true });
    });
  }, [path, navType]);
}

export function Shell({ me, children }: { me: Me; children: ReactNode }) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [jumpOpen, setJumpOpen] = useState(false);
  const menuTitle = useId();
  const openJump = useCallback(() => {
    setMenuOpen(false);
    setJumpOpen(true);
  }, []);
  useQuickJumpShortcut(openJump);
  usePageSearchShortcut();
  const counts = useNavCounts();
  const waiting = (counts.findings ?? 0) + (counts.downloads ?? 0) + (counts.upcoming ?? 0);
  const location = useLocation();
  usePageStart(location.pathname);
  // Findings uses the full viewport height for its virtualized table.
  const fill = /^\/(findings|logs)/.test(location.pathname);

  return (
    <div className={s.shell}>
      <a className={s.skip} href="#main" onClick={skipToMain}>
        Skip to content
      </a>
      <aside className={s.sidebar}>
        <p className={s.brand}>
          <span className={s.logo} aria-hidden="true">
            ◆
          </span>
          predatarr
        </p>
        <JumpButton onOpen={openJump} />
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
        <span className={s.topActions}>
          <Button variant="ghost" icon aria-label="Go to" onClick={openJump}>
            <svg
              className={s.navIcon}
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              aria-hidden="true"
            >
              <path d={SEARCH_ICON} />
            </svg>
          </Button>
          <Button
            variant="ghost"
            aria-label={waiting ? "Open menu, something waits for you" : "Open menu"}
            aria-haspopup="dialog"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen(true)}
          >
            ☰ <span>Menu</span>
            {waiting > 0 && <span className={s.menuDot} aria-hidden="true" />}
          </Button>
          {menuOpen && (
            <Dialog
              onClose={() => setMenuOpen(false)}
              className={s.drawer}
              aria-labelledby={menuTitle}
            >
              <div className={s.drawerHead}>
                <h2 id={menuTitle} className={s.brand}>
                  <span className={s.logo} aria-hidden="true">
                    ◆
                  </span>
                  predatarr
                </h2>
                <Button
                  variant="ghost"
                  icon
                  aria-label="Close menu"
                  onClick={() => setMenuOpen(false)}
                >
                  ✕
                </Button>
              </div>
              <Nav onNavigate={() => setMenuOpen(false)} />
              <UserBox me={me} />
            </Dialog>
          )}
        </span>
      </header>
      <QuickJump open={jumpOpen} onOpenChange={setJumpOpen} />

      <main id="main" tabIndex={-1} className={cx(s.main, fill && s.fill)}>
        {children}
      </main>
    </div>
  );
}
