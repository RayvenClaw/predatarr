import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap } from "../api/client";
import type { Hunt, Instance } from "../api/queries";
import { useLiveStatus } from "../lib/events";
import {
  COMMAND_LABEL,
  cycleErrorText,
  formatBytes,
  formatCount,
  label,
  plural,
} from "../lib/format";
import { HuntRecordChip, outcomeText } from "./HuntChips";
import s from "./HuntStatus.module.css";
import { Alert, cx, ErrorText, RelTime, ui } from "./ui";

/** A labelled meter: text always states the numbers, the bar is decoration. */
export function Meter({
  label: text,
  value,
  max,
  unit = "searches",
  detail,
}: {
  label: string;
  value: number;
  max: number;
  unit?: string;
  /** Said after the numbers, e.g. how many of them are still under way. */
  detail?: string;
}) {
  const pct = max > 0 ? Math.min(100, Math.round((value / max) * 100)) : 0;
  const level = pct >= 100 ? s.full : pct >= 80 ? s.high : undefined;
  return (
    <div className={s.meter}>
      <span>{text}</span>
      <span className={s.meterValue}>
        {formatCount(value)} / {formatCount(max)}
        {detail && ` · ${detail}`}
        {pct >= 100 && " · limit reached"}
      </span>
      <div
        className={s.track}
        role="meter"
        aria-label={text}
        aria-valuemin={0}
        aria-valuemax={max}
        aria-valuenow={Math.min(value, max)}
        aria-valuetext={`${formatCount(value)} of ${formatCount(max)} ${unit}`}
      >
        <div className={cx(s.bar, level)} style={{ width: `${pct}%` }} />
      </div>
    </div>
  );
}

function huntSummary(h: Hunt): string {
  const first = h.items[0]?.title;
  const more = h.item_count > 1 ? ` +${h.item_count - 1}` : "";
  return `${label(COMMAND_LABEL, h.command)}${first ? `: ${first}${more}` : ""}`;
}

export function RecentHunts({ instanceId }: { instanceId: number }) {
  // Live, hunt.updated refreshes the list; without the stream it is polled. Read while
  // rendering, so a dropped stream starts the poll at once.
  const live = useLiveStatus() === "open";
  const q = useQuery({
    queryKey: ["hunts", { instance: instanceId, limit: 5 }],
    queryFn: ({ signal }) =>
      unwrap(
        api.GET("/api/v1/hunts", {
          params: { query: { instance: instanceId, limit: 5, items: 1 } },
          signal,
        }),
      ),
    refetchInterval: live ? false : 60_000,
  });
  if (q.isError) return <ErrorText error={q.error} />;
  if (!q.data) return <p className={ui.hint}>Loading recent hunts…</p>;
  if (q.data.length === 0) return <p className={ui.hint}>No hunts yet.</p>;
  return (
    <ul className={s.recent}>
      {q.data.map((h) => (
        <li key={h.id}>
          <HuntRecordChip state={h.state} />
          <span className={s.recentText}>
            {huntSummary(h)}
            <span className={ui.hint}>
              {" "}
              · <RelTime at={h.finished_at ?? h.dispatched_at ?? h.created_at} />
              {outcomeText(h.outcome, h.command) && ` · ${outcomeText(h.outcome, h.command)}`}
            </span>
          </span>
        </li>
      ))}
    </ul>
  );
}

/** Search budget, queue, cycle timing and the outstanding command of one instance. */
export function HuntStatusBlock({ inst, recent = true }: { inst: Instance; recent?: boolean }) {
  const h = inst.hunt;
  const paused = !!inst.paused_reason || !inst.enabled;
  return (
    <div className={s.block}>
      <div className={s.meters}>
        <Meter label="Searches this hour" value={h.units_last_hour} max={h.hourly_cap} />
        <Meter label="Searches today" value={h.units_last_day} max={h.daily_cap} />
        <Meter
          label="Upgrades today"
          value={h.upgrades_last_day}
          max={h.daily_upgrade_cap}
          unit="upgrades"
          detail={
            h.upgrades_downloading > 0
              ? `${formatCount(h.upgrades_downloading)} still downloading`
              : undefined
          }
        />
      </div>
      <dl className={ui.meta}>
        <div>
          <dt>Queue</dt>
          <dd>
            {h.queue_total == null
              ? "not checked yet"
              : `${formatCount(h.queue_total)} in the *arr queue`}
            {h.queue_bytes != null &&
              h.queue_bytes > 0 &&
              ` · ${formatBytes(h.queue_bytes)} still to download`}
            {h.queue_checked_at ? (
              <>
                {" "}
                (checked <RelTime at={h.queue_checked_at} />)
              </>
            ) : null}
            {h.queue_total != null &&
              inst.settings.max_queue > 0 &&
              h.queue_total >= inst.settings.max_queue &&
              " · hunting waits for the queue"}
            {h.queue_bytes != null &&
              inst.settings.max_queue_gb > 0 &&
              h.queue_bytes >= inst.settings.max_queue_gb * 1024 ** 3 &&
              " · hunting waits for the queue to download"}
          </dd>
        </div>
        <div>
          <dt>Next cycle</dt>
          <dd>
            {paused ? (
              "paused"
            ) : inst.run.next_cycle_at ? (
              <RelTime at={inst.run.next_cycle_at} upcoming />
            ) : (
              "not scheduled"
            )}
            {inst.run.planned > 0 && ` · ${plural(inst.run.planned, "command")} planned`}
          </dd>
        </div>
        {!inst.settings.hunting_enabled && (
          <div>
            <dt>Hunting</dt>
            <dd>turned off in the settings</dd>
          </div>
        )}
        {inst.settings.hunting_enabled && inst.settings.window_mode !== "always" && (
          <div>
            <dt>Schedule</dt>
            <dd>
              {h.schedule_open
                ? "hunting is allowed now"
                : inst.settings.window_mode === "never_within"
                  ? "quiet hours: automatic searches wait"
                  : "outside the hunting window: automatic searches wait"}
              {h.schedule_changes_at && (
                <>
                  {` · ${h.schedule_open ? "closes" : "resumes"} `}
                  <RelTime at={h.schedule_changes_at} upcoming />
                </>
              )}
            </dd>
          </div>
        )}
        <div>
          <dt>Last cycle</dt>
          <dd>
            <RelTime at={h.last_cycle_at} />
          </dd>
        </div>
        <div>
          <dt>Waiting on</dt>
          <dd>
            {h.outstanding ? (
              <>
                {huntSummary(h.outstanding)} (sent{" "}
                <RelTime at={h.outstanding.dispatched_at ?? h.outstanding.created_at} />)
              </>
            ) : (
              "nothing"
            )}
          </dd>
        </div>
      </dl>
      {h.last_cycle_error && (
        <Alert tone="danger" icon="!">
          <strong>
            Last hunt cycle failed
            {h.consecutive_failures > 1 && ` (${h.consecutive_failures} times in a row)`}
          </strong>
          <span>{cycleErrorText(h.last_cycle_error)}</span>
          {h.last_cycle_error === "instance_auth_failed" && (
            <Link to={`/instances/${inst.id}?edit=1`}>Update the API key</Link>
          )}
        </Alert>
      )}
      {recent && (
        <div>
          <h3 className={s.title}>
            Recent hunts{" "}
            <Link className={s.more} to={`/activity?instance=${inst.id}`}>
              All activity <span aria-hidden="true">→</span>
            </Link>
          </h3>
          <RecentHunts instanceId={inst.id} />
        </div>
      )}
    </div>
  );
}
