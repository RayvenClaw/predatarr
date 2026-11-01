import { Link } from "react-router";
import { Alert, buttonClass, Card, Chip, RelTime, ui } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { VIEWS, type ViewKey } from "../discovery/model";
import { useDiscoveryStatus, useRules } from "../discovery/queries";
import s from "./Dashboard.module.css";

/** Sources whose last attempt failed (newer error than success). */
function failingSources(sources: Record<string, unknown>): string[] {
  const NAMES: Record<string, string> = {
    anilist: "AniList",
    arm: "ARM",
    kometa: "Kometa",
    fribb: "Fribb",
    kitsu: "Kitsu",
    jikan: "Jikan",
    tvmaze: "TVmaze",
    wikidata: "Wikidata",
  };
  return Object.entries(NAMES)
    .filter(([key]) => {
      const h = sources[key] as
        | { last_ok_at?: number | null; last_error_at?: number | null }
        | undefined;
      return !!h?.last_error_at && (!h.last_ok_at || h.last_error_at > h.last_ok_at);
    })
    .map(([, name]) => name);
}

/** A check that did not end `ok` (the server's `partial`, `truncated` and `failed`). */
const LAST_CHECK_LABEL: Record<string, string> = {
  partial: "Last check partly failed",
  truncated: "Last check cut short",
  failed: "Last check failed",
};

const TILE_VIEWS: ViewKey[] = ["proposed", "done", "waiting", "rejected"];

const sum = (counts: Record<string, number>, states: string[]) =>
  states.reduce((n, st) => n + (counts[st] ?? 0), 0);

/** Whether the card shows (its API answered): till then the dashboard keeps no cell for it. */
export function useDiscoveryShown() {
  const status = useDiscoveryStatus();
  const rules = useRules();
  return !!status.data && !!rules.data;
}

/**
 * Discovery at a glance. Hidden if its API isn't reachable. `className` places the
 * section: a cell of the instance grid, or a grid of its own when there are no instances.
 */
export function DiscoveryCard({ className }: { className?: string }) {
  const status = useDiscoveryStatus();
  const rules = useRules();
  const st = status.data;
  if (!st || !rules.data) return null;

  // The Upcoming tabs' own states, so each tile counts exactly the list it opens.
  const tiles = VIEWS.filter((v) => TILE_VIEWS.includes(v.key)).map((v) => ({
    label: v.label,
    value: sum(st.counts, [...v.states]),
    view: v.key === "proposed" ? "" : v.key,
  }));
  const failing = failingSources(st.sources as unknown as Record<string, unknown>);
  const noRules = rules.data.length === 0;

  return (
    <section aria-labelledby="discovery-card" className={className}>
      <Card className={s.card}>
        <div className={ui.cardHeader}>
          <div className={s.title}>
            <h2 id="discovery-card" className={s.name}>
              <Link to="/upcoming">Upcoming</Link>
            </h2>
            <span className={ui.hint}>
              {st.running ? (
                "Checking the sources now…"
              ) : st.last_run ? (
                <>
                  Checked <RelTime at={st.last_run.started_at} />
                </>
              ) : (
                "Never checked"
              )}
              {st.enabled ? (
                <>
                  {" · next "}
                  <RelTime at={st.next_run_at} empty="not scheduled" upcoming />
                </>
              ) : (
                " · automatic checks off"
              )}
            </span>
          </div>
          {st.last_run?.outcome && st.last_run.outcome !== "ok" && !st.running && (
            <Chip tone={st.last_run.outcome === "failed" ? "danger" : "warn"}>
              {LAST_CHECK_LABEL[st.last_run.outcome] ?? `Last check: ${st.last_run.outcome}`}
            </Chip>
          )}
        </div>

        <div className={s.body}>
          {noRules ? (
            <p className={ui.hint}>
              No discovery rules yet. A rule picks which announced anime, series or movies you want
              and whether it goes to Sonarr or Radarr automatically or waits for you here.
            </p>
          ) : (
            <ul className={s.counts}>
              {tiles.map((t) => (
                <li key={t.label}>
                  <Link className={s.count} to={t.view ? `/upcoming?view=${t.view}` : "/upcoming"}>
                    <span className={s.countValue}>{formatCount(t.value)}</span>{" "}
                    <span className={s.countLabel}>{t.label}</span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
          {failing.length > 0 && (
            <Alert tone="warn">
              {failing.join(", ")} failed on the last attempt. See Discovery for details.
            </Alert>
          )}
          <span className={ui.hint}>
            {formatCount(st.writes_last_24h)} of {formatCount(st.max_adds_per_day)} Sonarr and
            Radarr changes in the last 24 hours
          </span>
        </div>

        <div className={s.footer}>
          {noRules ? (
            <Link className={buttonClass("primary", "sm")} to="/discovery">
              Set up discovery
            </Link>
          ) : (
            <Link className={buttonClass("secondary", "sm")} to="/upcoming">
              Review shows
            </Link>
          )}
          <Link className={buttonClass("ghost", "sm")} to="/discovery">
            Rules and settings <span aria-hidden="true">→</span>
          </Link>
        </div>
      </Card>
    </section>
  );
}
