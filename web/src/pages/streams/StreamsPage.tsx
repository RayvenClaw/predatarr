import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import {
  Card,
  Chip,
  EmptyState,
  ErrorState,
  Loading,
  PageHeader,
  RelTime,
  Table,
  Tile,
  Tiles,
  cx,
  ui,
  type Tone,
} from "../../components/ui";
import { formatBytes, formatCount, formatMs, plural } from "../../lib/format";
import s from "./Streams.module.css";

type Status = Schemas["UsenetStatus"];
type Row = Schemas["StreamRow"];
type Provider = Schemas["ProviderStatus"];

const POLL_MS = 5_000;

const PHASE: Record<string, string> = {
  fetching_nzb: "Getting the release file",
  probing: "Reading the release",
  checking: "Checking the articles",
  opening: "Opening the video",
  ready: "Playing",
  browse: "Showing its files",
  failed: "Failed",
};

const ENDED_BY: Record<string, string> = {
  stopped: "Stopped",
  idle: "Left idle",
  settings_changed: "Provider settings changed",
  access_ended: "Its user or API key lost access",
  retried: "Started again",
  left: "Page closed",
  replaced: "Page closed, another stream started",
};

const HEALTH: Record<string, { label: string; tone: Tone }> = {
  ok: { label: "Complete", tone: "ok" },
  degraded: { label: "Gaps", tone: "warn" },
  failed: { label: "Too much missing", tone: "danger" },
};

const PACKING: Record<string, string> = {
  file: "Plain file",
  split: "Split file",
  rar: "RAR",
  "7z": "7z",
  zip: "ZIP",
};

/** Where a stream's articles are read from, by `on_disk`. */
const SOURCE: Record<string, string> = {
  all: "This server",
  part: "This server and Usenet",
  none: "Usenet",
};

function ProviderState({ p }: { p: Provider }) {
  if (p.breaker === "open") {
    const when = p.retry_in_ms != null ? `, next try in ${formatMs(p.retry_in_ms)}` : "";
    return (
      <Chip tone="danger" icon="✕">
        Not answering{when}
      </Chip>
    );
  }
  if (p.breaker === "half_open") return <Chip tone="warn">Trying again</Chip>;
  if (p.hold_ms != null) {
    return (
      <Chip tone="warn" icon="⚠">
        Asked to try later, {formatMs(p.hold_ms)} left
      </Chip>
    );
  }
  return (
    <Chip tone="ok" icon="✓">
      Working
    </Chip>
  );
}

function Providers({ status }: { status: Status }) {
  return (
    <Card aria-label="Usenet providers">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Usenet providers</h2>
        {!status.built ? (
          <EmptyState title="No connections yet">
            They are set up by the first stream. Providers are under{" "}
            <Link to="/settings/connections">Settings</Link>.
          </EmptyState>
        ) : (
          <>
            {!status.matches_settings && (
              <p className={cx(ui.hint, ui.flush)}>
                The provider settings changed since these connections were made. The next stream
                uses the new ones.
              </p>
            )}
            {/* Ten columns are wider than the card on a laptop: the table scrolls inside it. */}
            <div className={ui.tableWrap}>
              <Table aria-label="Provider connections">
                <thead>
                  <tr>
                    <th scope="col">Provider</th>
                    <th scope="col">State</th>
                    <th scope="col" className={ui.num}>
                      In use
                    </th>
                    <th scope="col" className={ui.num}>
                      Idle
                    </th>
                    {/* Short enough for one line each: spelled out they wrapped to three and made
                        the heading row twice as tall as the rows. The whole name is the tooltip,
                        the accessible name and a phone card's label. */}
                    {(
                      [
                        ["Try later", "Asked to try later", undefined],
                        ["Opened", "Connections opened", undefined],
                        ["Failed", "Failed to open", undefined],
                        [
                          "Broke",
                          "Broke in use",
                          "Connections that broke while a read used them, and were closed.",
                        ],
                      ] as const
                    ).map(([short, long, more]) => (
                      <th
                        key={short}
                        scope="col"
                        className={ui.num}
                        title={more ?? long}
                        aria-label={long}
                        data-long={long}
                      >
                        {short}
                      </th>
                    ))}
                    <th scope="col">Data this period</th>
                    <th scope="col">Last problem</th>
                  </tr>
                </thead>
                <tbody>
                  {status.providers.map((p) => (
                    <tr key={p.name}>
                      <td>
                        {p.name}{" "}
                        {p.backup && (
                          <Chip tone="info" title="Asked only when the others lack an article.">
                            Backup
                          </Chip>
                        )}
                      </td>
                      <td className={s.state}>
                        <ProviderState p={p} />
                      </td>
                      <td className={ui.num}>
                        {p.in_use} of {p.max_connections}
                      </td>
                      <td className={ui.num}>{formatCount(p.idle)}</td>
                      <td className={ui.num}>{formatCount(p.throttled)}</td>
                      <td className={ui.num}>{formatCount(p.dials_ok)}</td>
                      <td className={ui.num}>{formatCount(p.dials_failed)}</td>
                      <td className={ui.num}>{formatCount(p.broken_returns)}</td>
                      <td>
                        {p.quota ? (
                          <>
                            <span className={s.nowrap}>
                              {formatBytes(p.quota.used_bytes)} of{" "}
                              {formatBytes(p.quota.limit_bytes)}
                            </span>{" "}
                            {p.quota.standing === "near" && <Chip tone="warn">Last resort</Chip>}
                            {p.quota.standing === "spent" && <Chip tone="warn">Used up</Chip>}
                          </>
                        ) : (
                          "No quota"
                        )}
                      </td>
                      <td className={s.nowrap}>
                        <RelTime at={p.last_error_at} empty="None" />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </Table>
            </div>
            {status.fetch && <Fetch f={status.fetch} />}
          </>
        )}
      </div>
    </Card>
  );
}

function Fetch({ f }: { f: NonNullable<Status["fetch"]> }) {
  // Every article asked for ends in one of these: a failed one was asked for too.
  const asked = f.fetched + f.cache_hits + f.missing + f.unavailable;
  return (
    <Tiles label="Articles since the connections were made">
      <Tile
        label="Fetched"
        value={formatCount(f.fetched)}
        note={`${formatCount(f.in_flight)} right now.`}
      />
      <Tile
        label="From memory"
        value={formatCount(f.cache_hits)}
        note={`${formatBytes(f.cache_bytes)} of ${formatBytes(f.cache_capacity_bytes)} held.`}
      />
      <Tile
        label="Could not be read"
        value={formatCount(f.missing + f.unavailable)}
        note={
          asked > 0
            ? `${formatCount(f.missing)} missing, ${formatCount(f.unavailable)} unavailable.`
            : "Nothing asked yet."
        }
      />
      <Tile
        label="Waited for a provider"
        value={formatCount(f.waits)}
        note={`${plural(f.retries, "retry", "retries")}.`}
      />
    </Tiles>
  );
}

function Common({ r }: { r: Row }) {
  const health = r.health ? HEALTH[r.health] : undefined;
  return (
    <>
      <td>{r.packing ? (PACKING[r.packing] ?? r.packing) : "Not read"}</td>
      <td>{r.on_disk ? (SOURCE[r.on_disk] ?? r.on_disk) : "Not known yet"}</td>
      <td>{health ? <Chip tone={health.tone}>{health.label}</Chip> : "Not checked"}</td>
      <td className={ui.num}>{formatBytes(r.bytes_read)}</td>
    </>
  );
}

function Running({ rows }: { rows: Row[] }) {
  return (
    <Card aria-label="Running streams">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Running</h2>
        {rows.length === 0 ? (
          <EmptyState title="Nothing is playing" />
        ) : (
          <div className={ui.tableWrap}>
            <Table aria-label="Streams running now">
              <thead>
                <tr>
                  <th scope="col">State</th>
                  <th scope="col">Started</th>
                  <th scope="col" className={s.nowrap}>
                    Posted as
                  </th>
                  <th scope="col">Streamed from</th>
                  <th scope="col">Articles</th>
                  <th scope="col" className={ui.num}>
                    Read
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.id}>
                    <td>
                      {/* Another user's stream does not open in this player. */}
                      {r.mine ? (
                        <Link to={`/watch/${r.id}`}>{PHASE[r.phase] ?? r.phase}</Link>
                      ) : (
                        (PHASE[r.phase] ?? r.phase)
                      )}
                    </td>
                    <td className={s.nowrap}>
                      <RelTime at={r.created_at} />
                    </td>
                    <Common r={r} />
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        )}
      </div>
    </Card>
  );
}

function Ended({ rows }: { rows: Row[] }) {
  return (
    <Card aria-label="Ended streams">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Ended</h2>
        <p className={cx(ui.hint, ui.flush)}>
          The last ones since predatarr started; a restart clears this list. Names stay out of it on
          purpose.
        </p>
        {rows.length === 0 ? (
          <EmptyState title="No stream has ended yet" />
        ) : (
          <div className={ui.tableWrap}>
            <Table aria-label="Streams that ended">
              <thead>
                <tr>
                  <th scope="col">Ended</th>
                  <th scope="col">How</th>
                  <th scope="col" className={s.nowrap}>
                    Posted as
                  </th>
                  <th scope="col">Streamed from</th>
                  <th scope="col">Articles</th>
                  <th scope="col" className={ui.num}>
                    Read
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.id}>
                    <td className={s.nowrap}>
                      <RelTime at={r.ended_at} />
                    </td>
                    <td className={ui.cellLong}>
                      {r.failure_message ?? ENDED_BY[r.ended_by ?? ""] ?? r.ended_by}
                    </td>
                    <Common r={r} />
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        )}
      </div>
    </Card>
  );
}

/** What is playing, what ended and how the Usenet providers are doing. */
export function StreamsPage() {
  const status = useQuery({
    queryKey: ["usenet", "status"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/usenet/status", { signal })),
    refetchInterval: POLL_MS,
  });
  const d = status.data;
  return (
    <>
      <PageHeader
        title="Streams"
        description="What is playing, what ended and why, and how your Usenet providers are doing."
      />
      {status.isPending && <Loading />}
      {status.isError && (
        <ErrorState
          stale={!!d}
          title="Could not load the streams"
          error={status.error}
          onRetry={() => void status.refetch()}
        />
      )}
      {d && (
        <div className={s.stack}>
          <Running rows={d.running} />
          <Providers status={d} />
          <Ended rows={d.ended} />
        </div>
      )}
    </>
  );
}
