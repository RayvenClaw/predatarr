/** What the extra searches of language titles bring, and the switches on them (spec §7.3). */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import {
  Button,
  Card,
  Checkbox,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Table,
  ui,
  cx,
} from "../../components/ui";
import { Segmented } from "../../components/RangePicker";
import { formatCount } from "../../lib/format";
import { YIELD_SOURCE, useTitleYield, type TitleYieldSettings } from "./queries";
import s from "./Titles.module.css";

const RANGES = [
  { value: 7, label: "7 days" },
  { value: 30, label: "30 days" },
  { value: 90, label: "90 days" },
];

const SOURCES = Object.keys(YIELD_SOURCE);

/** A whole number from the box, or null. */
const whole = (v: string) => (/^\d{1,6}$/.test(v.trim()) ? Number(v) : null);

const draftOf = (saved: TitleYieldSettings) => ({
  trim: saved.trim,
  min_queries: String(saved.min_queries),
  min_grabs: String(saved.min_grabs),
  window_days: String(saved.window_days),
  off: saved.off_sources,
});

function Settings({ saved }: { saved: TitleYieldSettings }) {
  const qc = useQueryClient();
  const [draft, setDraft] = useState(() => draftOf(saved));
  // New stored settings (this save's refetch, or another tab's) replace the draft in place: a
  // remount would drop the "Saved." note with the mutation and the focus with the button.
  const savedKey = JSON.stringify(saved);
  const [shownKey, setShownKey] = useState(savedKey);
  if (savedKey !== shownKey) {
    setShownKey(savedKey);
    setDraft(draftOf(saved));
  }
  const queries = whole(draft.min_queries);
  const grabs = whole(draft.min_grabs);
  const window = whole(draft.window_days);
  const bad =
    queries === null ||
    queries < 20 ||
    queries > 100_000 ||
    grabs === null ||
    grabs < 1 ||
    grabs > 1000 ||
    window === null ||
    window < 7 ||
    window > 90;
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/titles/yield/settings", {
          body: {
            trim: draft.trim,
            min_queries: queries ?? 300,
            min_grabs: grabs ?? 1,
            window_days: window ?? 30,
            off_sources: draft.off,
          },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["titles", "yield"] }),
  });
  const toggle = (source: string, on: boolean) =>
    setDraft((d) => ({ ...d, off: on ? d.off.filter((x) => x !== source) : [...d.off, source] }));
  return (
    <form
      className={cx(s.stack, s.section)}
      onSubmit={(e) => {
        e.preventDefault();
        if (!bad) save.mutate();
      }}
    >
      <h3 className={cx(ui.cardTitle, ui.flush)}>Switches</h3>
      <fieldset className={ui.fieldset}>
        <legend className={ui.hint}>Search by titles from</legend>
        {SOURCES.map((source) => (
          <Checkbox
            key={source}
            label={YIELD_SOURCE[source] ?? source}
            checked={!draft.off.includes(source)}
            onChange={(on) => toggle(source, on)}
          />
        ))}
      </fieldset>
      <Checkbox
        label="Stop the searches of a title source on an indexer where they never paid off"
        hint="A source is stopped on one indexer of one instance when, over the period below, it ran at least the searches below and fewer releases than the grabs below were taken. It is tried again once its old numbers have left the period."
        checked={draft.trim}
        onChange={(trim) => setDraft((d) => ({ ...d, trim }))}
      />
      <div className={ui.filterGrid}>
        <Field label="Searches before stopping (20–100,000)">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              value={draft.min_queries}
              onChange={(e) => setDraft((d) => ({ ...d, min_queries: e.target.value }))}
            />
          )}
        </Field>
        <Field label="Releases grabbed to keep going (1–1,000)">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              value={draft.min_grabs}
              onChange={(e) => setDraft((d) => ({ ...d, min_grabs: e.target.value }))}
            />
          )}
        </Field>
        <Field label="Period in days (7–90)">
          {(p) => (
            <input
              {...p}
              className={ui.input}
              inputMode="numeric"
              value={draft.window_days}
              onChange={(e) => setDraft((d) => ({ ...d, window_days: e.target.value }))}
            />
          )}
        </Field>
      </div>
      <div>
        <Button type="submit" variant="primary" busy={save.isPending} disabled={bad}>
          Save switches
        </Button>
        {save.isSuccess && <span className={ui.hint}> Saved.</span>}
      </div>
      <ErrorText error={save.error} />
    </form>
  );
}

export function Yield() {
  const [days, setDays] = useState(30);
  const y = useTitleYield(days);
  const rows = y.data?.rows ?? [];
  return (
    <Card aria-label="What the extra searches bring">
      <div className={s.stack}>
        {/* Flush: the stack's gap already spaces the header from the hint below it. */}
        <div className={cx(ui.cardHeader, ui.flush)}>
          <h2 className={cx(ui.cardTitle, ui.flush)}>What the extra searches bring</h2>
          <Segmented label="Yield period" options={RANGES} value={days} onChange={setDays} />
        </div>
        <p className={cx(ui.hint, ui.flush)}>
          Every extra text search costs the indexer a query. For each indexer and the source of the
          title it searched for: how many ran, how many releases they found that the *arr&apos;s own
          search did not, how many of those were sent on, and how many the *arr grabbed.
        </p>
        {y.isPending && <Loading />}
        {y.isError && (
          <ErrorState
            stale={!!y.data}
            title="Could not load what the extra searches bring"
            error={y.error}
            onRetry={() => void y.refetch()}
          />
        )}
        {y.data && rows.length === 0 && <EmptyState title="No extra searches in this period" />}
        {rows.length > 0 && (
          <div className={ui.tableWrap}>
            <Table aria-label="Yield per indexer and title source">
              <thead>
                <tr>
                  <th scope="col">Instance</th>
                  <th scope="col">Indexer</th>
                  <th scope="col">Titles from</th>
                  <th scope="col" className={ui.num}>
                    Searches
                  </th>
                  <th scope="col" className={ui.num}>
                    New releases
                  </th>
                  <th scope="col" className={ui.num}>
                    Sent on
                  </th>
                  <th scope="col" className={ui.num}>
                    Grabbed
                  </th>
                  <th scope="col">State</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={`${r.instance_id}-${r.indexer_id}-${r.source}`}>
                    <td>{r.instance}</td>
                    <td>{r.indexer}</td>
                    <td>{YIELD_SOURCE[r.source] ?? r.source}</td>
                    <td className={ui.num}>{formatCount(r.queries)}</td>
                    <td className={ui.num}>{formatCount(r.fresh)}</td>
                    <td className={ui.num}>{formatCount(r.sent)}</td>
                    <td className={ui.num}>{formatCount(r.grabs)}</td>
                    <td>
                      {r.stopped ? (
                        <Chip tone="warn">Stopped</Chip>
                      ) : (
                        <Chip tone="ok">Running</Chip>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </Table>
          </div>
        )}
        {y.data && <Settings saved={y.data.settings} />}
      </div>
    </Card>
  );
}
