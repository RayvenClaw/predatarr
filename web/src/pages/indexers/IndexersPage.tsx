import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { Menu, MenuItem } from "../../components/Menu";
import { PHONE, useMediaQuery } from "../../lib/hooks";
import { api, unwrap } from "../../api/client";
import { languageName, useLanguages } from "../../api/queries";
import {
  Button,
  buttonClass,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Loading,
  PageHeader,
  RelTime,
  ui,
} from "../../components/ui";
import { Sparkline } from "../../components/Sparkline";
import { formatCount, plural } from "../../lib/format";
import { cx } from "../../components/ui";
import { IndexerForm } from "./IndexerForm";
import { BulkBar, bulkText, inTurns, testStored, TestResult, type TestState } from "./bulk";
import { LinkDialog } from "./LinkDialog";
import { AccountEndNote } from "../../components/AccountEnd";
import { HealthChip, HealthProblem, LimitNote, usageText } from "./Health";
import {
  indexerKeys,
  useIndexers,
  useIndexerWeek,
  type Indexer,
  type IndexerStats,
} from "./queries";
import s from "./Indexers.module.css";
import { HELP } from "../../app/help";

/** Queries, cache hits and failed searches over the last seven days. */
function WeekLine({ week }: { week: IndexerStats }) {
  const text = `Last 7 days: ${formatCount(week.queries)} queried, ${formatCount(week.cache_hits)} from the cache, ${formatCount(week.searches_failed)} failed`;
  const busy = week.queries + week.cache_hits + week.searches_failed > 0;
  return (
    <span className={s.week}>
      <span className={ui.hint}>{text}</span>
      {busy && (
        <Sparkline
          label="Per day: queried, solid; from the cache, dashed; failed, dotted"
          series={[
            { tone: 0, values: week.days.map((d) => d.queries) },
            { tone: 1, values: week.days.map((d) => d.cache_hits) },
            { tone: 2, values: week.days.map((d) => d.failed) },
          ]}
        />
      )}
    </span>
  );
}

function IndexerRow({
  ix,
  week,
  onEdit,
  onLinks,
  chosen,
  onChoose,
  test,
  onTest,
}: {
  ix: Indexer;
  chosen: boolean;
  onChoose: (on: boolean) => void;
  /** The last test of this row, if any. */
  test: TestState | undefined;
  onTest: () => void;
  /** Its last seven days; absent until they load, or when they could not. */
  week: IndexerStats | undefined;
  onEdit: () => void;
  onLinks: () => void;
}) {
  const langs = useLanguages();
  const qc = useQueryClient();
  const forget = useMutation({
    mutationFn: () =>
      unwrap(
        api.DELETE("/api/v1/indexers/{id}/learned-limit", { params: { path: { id: ix.id } } }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.all }),
  });
  const remove = useMutation({
    mutationFn: () =>
      unwrap(api.DELETE("/api/v1/indexers/{id}", { params: { path: { id: ix.id } } })),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.all }),
  });
  const used = ix.links.filter((l) => l.enabled).length;
  return (
    <li>
      <Card>
        {/* Name and state left, the actions always top right: beside the facts they sat at mid
            height in one card and under the text in the next, wherever a long line pushed them. */}
        <div className={s.head}>
          <div className={ui.rowMain}>
            <span className={s.pick}>
              <input
                type="checkbox"
                checked={chosen}
                onChange={(e) => onChoose(e.target.checked)}
                aria-label={`Choose ${ix.name}`}
              />
              <h2 className={ui.rowTitle}>{ix.name}</h2>
            </span>
            <span className={ui.rowMeta}>
              <Chip tone="outline">{ix.protocol === "usenet" ? "Usenet" : "Torrent"}</Chip>
              <HealthChip ix={ix} />
              <span className={ui.hint}>Used by {plural(used, "instance")}</span>
            </span>
          </div>
          <div className={ui.actions}>
            <Button
              onClick={onTest}
              disabled={test?.state === "running"}
              aria-label={`Test ${ix.name}`}
            >
              Test
            </Button>
            <Button onClick={onLinks} aria-label={`Instances for ${ix.name}`}>
              Instances
            </Button>
            <Button onClick={onEdit} aria-label={`Edit ${ix.name}`}>
              Edit
            </Button>
            <Confirm
              trigger={
                <Button variant="danger" aria-label={`Delete ${ix.name}`}>
                  Delete
                </Button>
              }
              title={`Delete ${ix.name}?`}
              description="Its cached answers and links are removed. An instance's shared entry goes on the next sync only if no other indexer of this protocol stays linked."
              confirmLabel="Delete indexer"
              onConfirm={() => remove.mutateAsync()}
            />
          </div>
        </div>
        <div className={cx(ui.rowMain, s.facts)}>
          <span className={ui.hint}>{ix.base_url}</span>
          {/* Not a live region: the page polls, and every minute "Retrying in 5 minutes" turns
                into "in 4 minutes", which would be read out again for each backed-off indexer. */}
          <HealthProblem ix={ix} />
          <LimitNote ix={ix} onForget={() => forget.mutate()} forgetting={forget.isPending} />
          <ErrorText error={forget.error} />
          <AccountEndNote date={ix.account_ends_on} />
          <span className={ui.hint}>
            {usageText(ix)}
            {ix.proxy_id != null ? "\u00a0· through a proxy" : ""}
          </span>
          {week && <WeekLine week={week} />}
          <TestResult result={test} />
          {ix.ignores_ids && <span className={ui.hint}>Searched by title: it ignores ids</span>}
          {ix.multi_languages.length > 0 && (
            <span className={ui.hint}>
              MULTi means {ix.multi_languages.map((c) => languageName(langs.data, c)).join(", ")}
            </span>
          )}
          {ix.identify_as_sonarr && <span className={ui.hint}>Identifies as Sonarr</span>}
          {ix.cache_max_age_minutes != null && (
            <span className={ui.hint}>
              Cached answers served up to {ix.cache_max_age_minutes} min old
            </span>
          )}
          {ix.rss_prefetch_minutes != null && (
            <span className={ui.hint}>
              RSS fetched every {ix.rss_prefetch_minutes} min ·{" "}
              {ix.rss_feeds ? `${plural(ix.rss_feeds, "feed")} polled` : "no instance polls it yet"}
            </span>
          )}
          {ix.last_ok_at && (
            <span className={ui.hint}>
              Last answered <RelTime at={ix.last_ok_at} />
            </span>
          )}
        </div>
      </Card>
    </li>
  );
}

export function IndexersPage() {
  const phone = useMediaQuery(PHONE);
  const navigate = useNavigate();
  const qc = useQueryClient();
  const list = useIndexers({ poll: true });
  const week = useIndexerWeek();
  const weeks = new Map(week.data?.indexers.map((w) => [w.id, w]));
  const [editing, setEditing] = useState<Indexer | "new" | null>(null);
  const [linking, setLinking] = useState<number | null>(null);
  const linked = list.data?.find((i) => i.id === linking);
  const [chosen, setChosen] = useState<ReadonlySet<number>>(new Set());
  const [tests, setTests] = useState<ReadonlyMap<number, TestState>>(new Map());
  const [testingAll, setTestingAll] = useState(false);
  const setTest = (id: number, t: TestState) => setTests((m) => new Map(m).set(id, t));
  const [bulkNote, setBulkNote] = useState("");
  const test = async (ix: Indexer) => {
    setTest(ix.id, { state: "running" });
    const r = await testStored(ix);
    setTest(ix.id, r);
    // A passed test of the stored connection clears its backoff and a refused key on the server.
    if (r.state === "ok") void qc.invalidateQueries({ queryKey: indexerKeys.all });
  };
  async function testAll() {
    setTestingAll(true);
    await inTurns(list.data ?? [], 2, test);
    setTestingAll(false);
  }
  // Rows deleted since stay out of the choice.
  const add = (
    <Button variant="primary" onClick={() => setEditing("new")}>
      <span aria-hidden="true">+</span> Add indexer
    </Button>
  );
  const picked = (list.data ?? []).filter((i) => chosen.has(i.id));
  const choose = (id: number, on: boolean) =>
    setChosen((c) => {
      const n = new Set(c);
      if (on) n.add(id);
      else n.delete(id);
      return n;
    });

  return (
    <>
      <PageHeader
        title="Indexers"
        help={HELP.indexers}
        description="The Newznab and Torznab indexers predatarr proxies and caches for your instances."
        actions={
          phone ? (
            // One main action in reach, the rest behind a menu: four buttons filled two rows.
            <>
              {add}
              <Menu button={{ children: "More" }} align="end">
                {list.data && list.data.length > 0 && (
                  <MenuItem onSelect={() => void testAll()}>
                    {testingAll ? "Testing…" : "Test all"}
                  </MenuItem>
                )}
                <MenuItem onSelect={() => navigate("/indexers/requests")}>Request log</MenuItem>
                <MenuItem onSelect={() => navigate("/indexers/clients")}>Client keys</MenuItem>
                <MenuItem onSelect={() => navigate("/indexers/import")}>
                  Import from Prowlarr
                </MenuItem>
              </Menu>
            </>
          ) : (
            <>
              {list.data && list.data.length > 0 && (
                <Button onClick={() => void testAll()} disabled={testingAll}>
                  {testingAll ? "Testing…" : "Test all"}
                </Button>
              )}
              <Link className={buttonClass()} to="/indexers/requests">
                Request log
              </Link>
              <Link className={buttonClass()} to="/indexers/clients">
                Client keys
              </Link>
              <Link className={buttonClass()} to="/indexers/import">
                Import from Prowlarr
              </Link>
              {add}
            </>
          )
        }
      />
      {list.isPending && <Loading />}
      {/* A failed poll keeps the list; only a first load that failed has nothing to show. */}
      {list.isError && !list.data && (
        <ErrorState error={list.error} onRetry={() => void list.refetch()} />
      )}
      {list.data?.length === 0 && (
        <Card>
          <EmptyState title="No indexers yet" action={add}>
            Add one, link it to an instance, then let the{" "}
            <Link to="/indexers/sync">Index sync page</Link> put it there.
          </EmptyState>
        </Card>
      )}
      {list.data && list.data.length > 0 && (
        <>
          <div className={s.bulk}>
            <label className={s.pick}>
              <input
                type="checkbox"
                checked={picked.length === list.data.length}
                onChange={(e) =>
                  setChosen(e.target.checked ? new Set(list.data.map((i) => i.id)) : new Set())
                }
              />
              Choose all
            </label>
          </div>
          {picked.length > 0 && (
            <BulkBar
              chosen={picked}
              onDone={(r, body) => {
                setChosen(new Set());
                setBulkNote(bulkText(r, body));
              }}
            />
          )}
          <span className={bulkNote ? ui.hint : "visually-hidden"} role="status">
            {bulkNote}
          </span>
          <ul className={ui.list} aria-label="Indexer list">
            {list.data.map((ix) => (
              <IndexerRow
                key={ix.id}
                ix={ix}
                week={weeks.get(ix.id)}
                onEdit={() => setEditing(ix)}
                onLinks={() => setLinking(ix.id)}
                chosen={chosen.has(ix.id)}
                onChoose={(on) => choose(ix.id, on)}
                test={tests.get(ix.id)}
                onTest={() => void test(ix)}
              />
            ))}
          </ul>
        </>
      )}
      {editing && (
        <IndexerForm
          key={editing === "new" ? "new" : editing.id}
          indexer={editing === "new" ? null : editing}
          open
          onOpenChange={(o) => !o && setEditing(null)}
        />
      )}
      {linked && <LinkDialog indexer={linked} open onOpenChange={(o) => !o && setLinking(null)} />}
    </>
  );
}
