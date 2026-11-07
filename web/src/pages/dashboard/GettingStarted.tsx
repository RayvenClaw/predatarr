import { useQueries } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { keys, useInstances, useTargets } from "../../api/queries";
import { useNavCounts } from "../../app/navCounts";
import { Button, buttonClass, Card, cx, ui } from "../../components/ui";
import { formatCount } from "../../lib/format";
import s from "./GettingStarted.module.css";

const HIDDEN_KEY = "predatarr.guide.hidden";

function readHidden() {
  try {
    return localStorage.getItem(HIDDEN_KEY) === "1";
  } catch {
    return false;
  }
}

/** Whether the user hid the guide, kept in this browser. */
export function useGuideHidden(): [boolean, () => void] {
  const [hidden, setHidden] = useState(readHidden);
  const hide = () => {
    setHidden(true);
    try {
      localStorage.setItem(HIDDEN_KEY, "1");
    } catch {
      // Blocked storage: the guide shows again next time.
    }
  };
  return [hidden, hide];
}

interface Step {
  title: string;
  done: boolean;
  /** What the step is and why it matters, shown until it is done. */
  why: ReactNode;
  /** Where to do it. */
  action: { label: string; to: string };
}

/**
 * The few steps from a fresh install to predatarr hunting, each ticked from the real state, so a
 * new user sees where they are and what comes next. Gone once every step is done, or hidden.
 */
export function GettingStarted({ onHide }: { onHide: () => void }) {
  const instances = useInstances();
  const targets = useTargets();
  const list = instances.data ?? [];
  // The assignments say whether an instance has a target at all; the instance list does not.
  const assignments = useQueries({
    queries: list.map((i) => ({
      queryKey: keys.assignments(i.id),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        unwrap(
          api.GET("/api/v1/instances/{id}/assignments", {
            params: { path: { id: i.id } },
            signal,
          }),
        ),
    })),
  });
  // Wait for what the steps are ticked from; one that failed to load counts as not done.
  if (!instances.data || targets.isPending || assignments.some((a) => a.isPending)) return null;
  const unassigned = list.find((_, n) => {
    const a = assignments[n]?.data;
    // An override without a target only excludes: it gives nothing a target either.
    return (
      a &&
      a.default_target_id == null &&
      a.overrides.every((o) => o.target_id == null) &&
      (a.type_defaults ?? []).every((d) => d.target_id == null)
    );
  });
  const unsynced = list.find((i) => !i.last_sync.at);
  const steps: Step[] = [
    {
      title: "Connect Radarr or Sonarr",
      done: list.length > 0,
      why: "predatarr reads the library with the address and API key (in the *arr under Settings → General). It never deletes movies, series or files.",
      action: { label: "Add an instance", to: "/instances?add=1" },
    },
    {
      title: "Say what a good file has",
      done: (targets.data?.length ?? 0) > 0,
      why: "A target lists the audio and subtitle languages and the quality you want, for example English audio, or Japanese audio with English subtitles.",
      action: { label: "New target", to: "/targets/new" },
    },
    {
      title: "Give each instance a target",
      done: list.length > 0 && !unassigned && assignments.every((a) => a.data),
      why: unassigned
        ? `${unassigned.name} has no target yet, so nothing in it is checked. Pick a default target; tags can choose another one for some items.`
        : "Pick a default target per instance; tags can choose another one for some items.",
      action: {
        label: "Choose targets",
        to: unassigned ? `/instances/${unassigned.id}?tab=assignments` : "/instances",
      },
    },
    {
      title: "Let the first sync finish",
      done: list.length > 0 && !unsynced,
      why: "predatarr reads the library, checks every file against its target and then hunts for fixes by itself, within the limits on the instance's Settings tab.",
      action: {
        label: "Watch it on the instance",
        to: unsynced ? `/instances/${unsynced.id}` : "/",
      },
    },
  ];
  const current = steps.findIndex((st) => !st.done);
  if (current < 0) return null;

  return (
    <Card className={s.guide} aria-labelledby="guide-title">
      <div className={s.head}>
        <div>
          <h2 id="guide-title" className={ui.cardTitle}>
            Get started
          </h2>
          <p className={ui.hint}>
            {steps.filter((st) => st.done).length} of {steps.length} steps done. predatarr works by
            itself once they are.
          </p>
        </div>
        <Button variant="ghost" size="sm" onClick={onHide}>
          Hide guide
        </Button>
      </div>
      <ol className={s.steps}>
        {steps.map((st, i) => (
          <li
            key={st.title}
            className={cx(s.step, st.done && s.done, i === current && s.current)}
            aria-current={i === current ? "step" : undefined}
          >
            <span className={s.marker} aria-hidden="true">
              {st.done ? "✓" : i + 1}
            </span>
            <div className={s.body}>
              <h3 className={s.title}>
                {st.title}
                {st.done && <span className="visually-hidden"> (done)</span>}
              </h3>
              {!st.done && <p className={s.why}>{st.why}</p>}
              {i === current && (
                <Link className={buttonClass("primary", "sm")} to={st.action.to}>
                  {st.action.label}
                </Link>
              )}
            </div>
          </li>
        ))}
      </ol>
      <p className={cx(ui.hint, s.optional)}>
        Optional, any time: <Link to="/indexers">indexers</Link> for faster, cached searches,{" "}
        <Link to="/discovery">discovery</Link> for new anime, series and movies, and Bazarr for
        subtitles on the instance's Overview tab.
      </p>
    </Card>
  );
}

/**
 * What waits for the user across every feature, each with where to act. Only what has something
 * waiting is listed; with nothing, one line says predatarr carries on alone.
 */
export function WaitingForYou() {
  // The dashboard loads and polls the counts at its own pace.
  const counts = useNavCounts({ fetchStats: false });
  const items = [
    {
      count: counts.findings,
      label: "below target or without a file",
      note: "predatarr hunts for fixes by itself. See why each one misses.",
      to: "/findings?status=violation,missing",
      action: "Open findings",
    },
    {
      count: counts.downloads,
      label: "downloads wait for your decision",
      note: "Stuck in the *arr queue: approve or dismiss what predatarr proposes.",
      to: "/downloads",
      action: "Review downloads",
    },
    {
      count: counts.upcoming,
      label: "announced titles to review",
      note: "Shows that match your discovery rules.",
      to: "/upcoming",
      action: "Review titles",
    },
  ].filter((i) => (i.count ?? 0) > 0);

  // Calm only once every count is in: one that failed may be the one waiting.
  const known = [counts.findings, counts.downloads, counts.upcoming].every((c) => c !== undefined);
  if (counts.findings === undefined || (items.length === 0 && !known)) return null;
  return (
    <section aria-labelledby="waiting-title" className={s.waiting}>
      <h2 id="waiting-title" className="visually-hidden">
        Waiting for you
      </h2>
      {items.length === 0 ? (
        <p className={s.calm}>
          <span className={s.calmDot} aria-hidden="true" />
          Nothing needs you right now. predatarr keeps checking and hunting by itself.
        </p>
      ) : (
        <ul className={s.waitList}>
          {items.map((i) => (
            <li key={i.to}>
              <Link className={s.wait} to={i.to}>
                <span className={s.waitCount}>{formatCount(i.count ?? 0)}</span>{" "}
                <span className={s.waitText}>
                  <span className={s.waitLabel}>{i.label}</span>{" "}
                  <span className={s.waitNote}>{i.note}</span>
                </span>
                <span className={s.waitAction} aria-hidden="true">
                  {i.action} →
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
