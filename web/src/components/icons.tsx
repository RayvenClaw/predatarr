import {
  Bookmark,
  Check,
  ChartColumn,
  ChartLine,
  CircleAlert,
  CircleQuestionMark,
  Database,
  Download,
  Film,
  Funnel,
  HardDrive,
  Info,
  Languages,
  LayoutDashboard,
  Library,
  List,
  type LucideIcon,
  MapPin,
  Menu,
  Minus,
  Monitor,
  Pause,
  Moon,
  Plus,
  RefreshCw,
  RotateCw,
  Rss,
  ScrollText,
  Search,
  Server,
  Settings,
  Sparkles,
  SquarePlay,
  Sun,
  Target,
  TriangleAlert,
  Workflow,
  X,
  Zap,
} from "lucide-react";

/**
 * The app's icons: Lucide, imported one by one so the bundle carries only these. Every icon in the
 * GUI comes through here or from "lucide-react" directly; there are no glyphs and no hand-drawn
 * paths.
 */
export const NAV_ICONS = {
  dashboard: LayoutDashboard,
  findings: List,
  library: Library,
  target: Target,
  activity: Zap,
  history: ChartLine,
  download: Download,
  sparkle: Sparkles,
  search: Search,
  bookmark: Bookmark,
  indexers: Rss,
  sync: RefreshCw,
  bars: ChartColumn,
  flow: Workflow,
  line: ChartLine,
  cache: Database,
  filter: Funnel,
  pin: MapPin,
  storage: HardDrive,
  film: Film,
  stuck: CircleQuestionMark,
  titles: Languages,
  server: Server,
  logs: ScrollText,
  play: SquarePlay,
  settings: Settings,
  menu: Menu,
  plus: Plus,
} satisfies Record<string, LucideIcon>;

export type NavIconName = keyof typeof NAV_ICONS;

/** The text marks callers pass a Chip or Alert, and the icon each one draws. */
const STATUS_ICONS: Record<string, LucideIcon> = {
  "✓": Check,
  "✕": X,
  "⚠": TriangleAlert,
  "!": CircleAlert,
  i: Info,
  "–": Minus,
  "?": CircleQuestionMark,
  "↻": RotateCw,
  "‖": Pause,
};

export const THEME_ICONS = { light: Sun, dark: Moon, system: Monitor } as const;

/** A status mark: a known mark draws its icon, anything else (a count, a letter) stays text. */
export function StatusIcon({ mark }: { mark: string }) {
  const Icon = STATUS_ICONS[mark];
  return Icon ? <Icon size="1em" strokeWidth={2.25} aria-hidden="true" /> : <>{mark}</>;
}
