import {
  useCallback,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { Link, matchPath, NavLink, useLocation, useNavigationType } from "react-router";
import { Logo } from "../components/Logo";
import { Menu, MenuItem, MenuLabel, MenuSeparator } from "../components/Menu";
import { Button, cx, Dialog, ui } from "../components/ui";
import { useLiveStatus } from "../lib/events";
import { saveDensity, useDensityPref, type DensityPref } from "../lib/density";
import { saveTheme, useThemePref, type ThemePref } from "../lib/theme";
import { ChevronRight, Search, X } from "lucide-react";
import { NAV_ICONS, THEME_ICONS, type NavIconName } from "../components/icons";
import { formatCount } from "../lib/format";
import { PHONE, useMediaQuery } from "../lib/hooks";
import { shows, useSavedViews } from "../lib/views";
import { ConnectionHealth } from "./ConnectionHealth";
import { UpdateButton, UpdatedNotice } from "./News";
import { useLogout, type Me } from "./auth";
import { NAV_SECTIONS, type NavItem, type NavSection } from "./nav";
import { useNavCounts, type NavCounts } from "./navCounts";
import { QuickJump, shortcutLabel, usePageSearchShortcut, useQuickJumpShortcut } from "./QuickJump";
import { TrustNotice } from "./TrustNotice";
import qj from "./QuickJump.module.css";

function JumpButton({ onOpen }: { onOpen: () => void }) {
  return (
    <button type="button" className={qj.trigger} onClick={onOpen}>
      <Search className={qj.triggerIcon} size={16} aria-hidden="true" />
      Go to…
      <kbd className={qj.shortcut} aria-hidden="true">
        {shortcutLabel()}
      </kbd>
    </button>
  );
}
import s from "./Shell.module.css";

function Icon({ name }: { name: NavIconName }) {
  const Glyph = NAV_ICONS[name];
  return <Glyph className={s.navIcon} size={18} strokeWidth={1.75} aria-hidden="true" />;
}

/** Which badge a route carries, and what its number means to a screen reader. */
const BADGES: Record<string, [keyof NavCounts, string]> = {
  "/findings": ["findings", "need attention"],
  "/downloads": ["downloads", "waiting for your decision"],
  "/upcoming": ["upcoming", "to review"],
};

/** What a route's badge says aloud after the page's name; nothing when nothing waits there. */
function badgeText(to: string, counts: NavCounts): string {
  const badge = BADGES[to];
  const count = badge ? counts[badge[0]] : undefined;
  // One spoken string: accessible-name joins drop the spaces at element edges.
  return badge && count ? `, ${formatCount(count)} ${badge[1]}` : "";
}

function Badge({ to, counts }: { to: string; counts: NavCounts }) {
  const badge = BADGES[to];
  const count = badge ? counts[badge[0]] : undefined;
  if (!badge || !count) return null;
  return (
    <>
      <span className="visually-hidden">{badgeText(to, counts)}</span>
      <span className={s.navCount} aria-hidden="true">
        {count > 999 ? "999+" : formatCount(count)}
      </span>
    </>
  );
}

/**
 * Whether the path is one of the section's pages (or lies below one that has no item of its own).
 */
function inSection(section: NavSection, pathname: string): boolean {
  return section.items.some(
    (n) =>
      matchPath({ path: n.to, end: n.end }, pathname) ||
      n.also?.some((p) => matchPath(p, pathname)),
  );
}

/** What waits in a section's pages together, for the badge of its folded link. */
function sectionCount(section: NavSection, counts: NavCounts): number {
  return section.items.reduce((sum, n) => {
    const badge = BADGES[n.to];
    return sum + ((badge && counts[badge[0]]) || 0);
  }, 0);
}

function NavLinks({
  items,
  counts,
  onNavigate,
  label,
  id,
}: {
  items: NavItem[];
  id?: string;
  counts: NavCounts;
  onNavigate?: () => void;
  /** Names the list when it is the pages of one section. */
  label?: string;
}) {
  const { pathname } = useLocation();
  // On one of its `also` pages an `end` item matches below its path, so NavLink marks it current
  // (class and aria-current) as on its own page.
  const end = (n: NavItem) => n.end && !n.also?.some((p) => matchPath(p, pathname));
  return (
    <ul className={cx(s.nav, label && s.nested)} aria-label={label} id={id}>
      {items.map((n) => (
        <li key={n.to}>
          <NavLink
            to={n.to + (n.search ?? "")}
            end={end(n)}
            onClick={onNavigate}
            className={({ isActive }) => cx(s.navLink, isActive && s.active)}
          >
            <Icon name={n.icon} />
            {n.label}
            <Badge to={n.to} counts={counts} />
          </NavLink>
        </li>
      ))}
    </ul>
  );
}

/** The Findings views pinned to the sidebar (SPEC §9.2.1), below the pages of Upgrades. */
function PinnedViews({ onNavigate }: { onNavigate?: () => void }) {
  const { pathname, search } = useLocation();
  const views = useSavedViews();
  const pinned = views.data?.filter((v) => v.sidebar) ?? [];
  if (pinned.length === 0) return null;
  return (
    <ul className={cx(s.nav, s.nested)} aria-label="Saved views">
      {pinned.map((v) => {
        const here = pathname === "/findings" && shows(v, search);
        return (
          <li key={v.id}>
            <Link
              to={`/findings?${v.query}`}
              className={cx(s.navLink, here && s.active)}
              aria-current={here ? "page" : undefined}
              onClick={onNavigate}
            >
              <Icon name="bookmark" />
              <span className={s.viewName} title={v.name}>
                {v.name}
              </span>
            </Link>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * One task of the sidebar. A section of one page is that page's link. A longer one is a button
 * that folds its pages open and shut; it starts open while one of its pages is current, so the
 * sidebar shows where you are and stays short.
 */
function SectionLinks({
  section,
  counts,
  onNavigate,
}: {
  section: NavSection;
  counts: NavCounts;
  onNavigate?: () => void;
}) {
  const { pathname } = useLocation();
  const listId = useId();
  const here = inSection(section, pathname);
  // What the user chose holds only while the current page stays inside or outside the section:
  // arriving in another section opens that one and folds this one again.
  const [chosen, setChosen] = useState<{ here: boolean; open: boolean } | null>(null);
  if (section.items.length === 1) {
    return <NavLinks items={section.items} counts={counts} onNavigate={onNavigate} />;
  }
  const open = chosen && chosen.here === here ? chosen.open : here;
  const waiting = sectionCount(section, counts);
  return (
    <>
      <button
        type="button"
        className={cx(s.navLink, s.section, here && s.sectionHere)}
        aria-expanded={open}
        aria-controls={listId}
        onClick={() => setChosen({ here, open: !open })}
      >
        <Icon name={section.icon} />
        {section.label}
        {!open && waiting > 0 && (
          <>
            <span className="visually-hidden">{`, ${formatCount(waiting)} waiting`}</span>
            <span className={s.navCount} aria-hidden="true">
              {waiting > 999 ? "999+" : formatCount(waiting)}
            </span>
          </>
        )}
        <ChevronRight
          className={cx(s.chevron, open && s.chevronOpen)}
          size={14}
          aria-hidden="true"
        />
      </button>
      {open && (
        <NavLinks
          id={listId}
          label={section.label}
          items={section.items}
          counts={counts}
          onNavigate={onNavigate}
        />
      )}
      {open && section.id === "upgrades" && <PinnedViews onNavigate={onNavigate} />}
    </>
  );
}

function Nav({ onNavigate }: { onNavigate?: () => void }) {
  const counts = useNavCounts();
  return (
    <nav aria-label="Main" className={s.groups}>
      <ul className={s.nav}>
        {NAV_SECTIONS.map((section) => (
          <li key={section.id}>
            <SectionLinks section={section} counts={counts} onNavigate={onNavigate} />
          </li>
        ))}
      </ul>
    </nav>
  );
}

const THEME_LABEL: Record<ThemePref, string> = { system: "System", light: "Light", dark: "Dark" };
const DENSITY_LABEL: Record<DensityPref, string> = {
  comfortable: "Comfortable",
  compact: "Compact",
};

function ThemeMenu() {
  const theme = useThemePref();
  const density = useDensityPref();
  const ThemeIcon = THEME_ICONS[theme];
  return (
    <Menu
      align="end"
      button={{
        variant: "ghost",
        size: "sm",
        className: ui.quiet,
        "aria-label": `Theme: ${THEME_LABEL[theme]}`,
        children: (
          <>
            <ThemeIcon size={16} aria-hidden="true" />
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
      <MenuSeparator />
      <MenuLabel>Density</MenuLabel>
      {(Object.keys(DENSITY_LABEL) as DensityPref[]).map((d) => (
        <MenuItem key={d} type="radio" checked={d === density} onSelect={() => saveDensity(d)}>
          {DENSITY_LABEL[d]}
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
        <Button
          variant="ghost"
          size="sm"
          className={ui.quiet}
          busy={signingOut}
          onClick={() => void signOut()}
        >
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

/** The pages a phone keeps one tap away, in the bar at the bottom of the screen. */
const DOCK: NavItem[] = ["/", "/library", "/findings", "/downloads"].flatMap((to) =>
  NAV_SECTIONS.flatMap((g) => g.items).filter((n) => n.to === to),
);

/**
 * A phone's bar at the bottom of the screen, in reach of a thumb: the pages used most, then
 * whatever the caller adds (the menu button, for every other page).
 */
function Dock({ counts, children }: { counts: NavCounts; children: ReactNode }) {
  return (
    <nav aria-label="Quick links" className={s.dock}>
      {DOCK.map((n) => (
        <NavLink
          key={n.to}
          to={n.to + (n.search ?? "")}
          end={n.end}
          className={({ isActive }) => cx(s.dockLink, isActive && s.dockActive)}
        >
          {/* The name first, so it starts what a screen reader says; the icon shows above it. */}
          <span>
            {n.label}
            <span className="visually-hidden">{badgeText(n.to, counts)}</span>
          </span>
          <span className={s.dockIcon} aria-hidden="true">
            <Icon name={n.icon} />
            <Badge to={n.to} counts={counts} />
          </span>
        </NavLink>
      ))}
      {children}
    </nav>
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
  // Findings and Logs fill the window's height with their list; on a phone the page scrolls.
  const fill = /^\/(findings|logs)/.test(location.pathname);
  const phone = useMediaQuery(PHONE);
  // The bottom bar shows the counts of its own pages; its menu button marks only the rest.
  const docked = DOCK.reduce((n, d) => {
    const badge = BADGES[d.to];
    return n + ((badge && counts[badge[0]]) || 0);
  }, 0);
  const others = waiting - docked;
  return (
    <div className={s.shell}>
      <a className={s.skip} href="#main" onClick={skipToMain}>
        Skip to content
      </a>
      <aside className={s.sidebar}>
        <div className={s.brandRow}>
          <p className={s.brand}>
            <Logo />
          </p>
          <span className={s.brandEnd}>
            <UpdateButton />
            <ConnectionHealth compact />
          </span>
        </div>
        <JumpButton onOpen={openJump} />
        <Nav />
        <UserBox me={me} />
      </aside>

      {/* A phone's top bar: the brand and Go to. Its menu button is in the bar at the bottom,
          where a thumb reaches it. */}
      <header className={s.topbar}>
        <p className={s.brand}>
          <Logo />
        </p>
        <span className={s.brandEnd}>
          <UpdateButton />
          <Button variant="ghost" icon aria-label="Go to" onClick={openJump}>
            <Search className={s.navIcon} size={18} aria-hidden="true" />
          </Button>
        </span>
      </header>
      {menuOpen && (
        <Dialog onClose={() => setMenuOpen(false)} className={s.drawer} aria-labelledby={menuTitle}>
          <div className={s.drawerHead}>
            <h2 id={menuTitle} className={s.brand}>
              <Logo />
            </h2>
            <Button variant="ghost" icon aria-label="Close menu" onClick={() => setMenuOpen(false)}>
              <X size={18} aria-hidden="true" />
            </Button>
          </div>
          <Nav onNavigate={() => setMenuOpen(false)} />
          <ConnectionHealth onNavigate={() => setMenuOpen(false)} />
          <UserBox me={me} />
        </Dialog>
      )}
      <UpdatedNotice />
      <QuickJump open={jumpOpen} onOpenChange={setJumpOpen} />

      <main id="main" tabIndex={-1} className={cx(s.main, fill && s.fill)}>
        <TrustNotice />
        {children}
      </main>
      {phone && (
        <Dock counts={counts}>
          <button
            type="button"
            className={s.dockLink}
            aria-label={others > 0 ? "Open menu, something waits for you" : "Open menu"}
            aria-haspopup="dialog"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen(true)}
          >
            <span aria-hidden="true">Menu</span>
            <span className={s.dockIcon} aria-hidden="true">
              <Icon name="menu" />
              {others > 0 && <span className={s.menuDot} />}
            </span>
          </button>
        </Dock>
      )}
    </div>
  );
}
