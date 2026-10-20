import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { useInstances } from "../../api/queries";
import {
  Alert,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  PageHeader,
  Select,
  Tile,
  Tiles,
  ui,
  cx,
} from "../../components/ui";
import { formatCount, formatRelative, plural } from "../../lib/format";
import { AliasesDialog } from "./AliasesDialog";
import {
  MATCH_TEXT,
  SKIP_REASON,
  SOURCE_NAME,
  sourceError,
  titleKeys,
  useRenames,
  useTitles,
  useTitleSources,
  type MatchResult,
  type TitleItem,
} from "./queries";
import s from "../indexers/Indexers.module.css";

const PAGE = 50;

function Sources() {
  const qc = useQueryClient();
  const sources = useTitleSources();
  const refresh = useMutation({
    mutationFn: (source: string) =>
      unwrap(api.POST("/api/v1/titles/refresh", { body: { source } })),
    onSuccess: () => void qc.invalidateQueries({ queryKey: titleKeys.sources }),
  });
  const d = sources.data;
  return (
    <Card aria-label="Sources">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Where the titles come from</h2>
        {sources.isPending && <Loading />}
        {sources.isError && (
          <ErrorState error={sources.error} onRetry={() => void sources.refetch()} />
        )}
        {d && (
          <>
            <Tiles label="Title counts" flat>
              <Tile label="Library items" value={formatCount(d.items)} />
              <Tile label="With an alternative title" value={formatCount(d.resolved)} />
              <Tile label="Used for matching" value={formatCount(d.indexed)} />
            </Tiles>
            <ul className={cx(ui.list, ui.divided)} aria-label="Sources">
              {d.sources.map((src) => (
                <li key={src.source} className={ui.row}>
                  <span className={ui.rowMain}>
                    <span className={ui.rowTitle}>{SOURCE_NAME[src.source] ?? src.source}</span>
                    <span className={ui.rowMeta}>
                      <Chip
                        tone={
                          src.running
                            ? "info"
                            : src.status === "ok"
                              ? "ok"
                              : src.status === "error"
                                ? "danger"
                                : "neutral"
                        }
                      >
                        {src.running
                          ? "Running"
                          : src.status === "never"
                            ? "Not run yet"
                            : src.status === "ok"
                              ? "Up to date"
                              : "Failed"}
                      </Chip>
                      {src.last_ok_at && <span>Last updated {formatRelative(src.last_ok_at)}</span>}
                      {src.rows_kept > 0 && <span>{src.rows_kept} titles</span>}
                    </span>
                    {src.last_error && (
                      <span role="status">
                        {sourceError(src.last_error)} The titles from before are kept.
                      </span>
                    )}
                  </span>
                  <Button
                    onClick={() => refresh.mutate(src.source)}
                    disabled={src.running || refresh.isPending}
                    aria-label={`Update ${SOURCE_NAME[src.source] ?? src.source} now`}
                  >
                    Update now
                  </Button>
                </li>
              ))}
            </ul>
            <ErrorText error={refresh.error} />
          </>
        )}
      </div>
    </Card>
  );
}

function Tester() {
  const instances = useInstances();
  const enabled = instances.data?.filter((i) => i.settings.titles_enabled) ?? [];
  const [instance, setInstance] = useState("");
  const [release, setRelease] = useState("");
  const chosen = instance || String(enabled[0]?.id ?? "");
  const check = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/titles/match", {
          body: { instance_id: Number(chosen), release_title: release.trim() },
        }),
      ),
  });
  const r: MatchResult | undefined = check.data;
  return (
    <Card aria-label="Try a release name">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Try a release name</h2>
        {instances.data && enabled.length === 0 ? (
          <p className={ui.hint}>
            Switch on “Use language titles” in an instance&apos;s settings to try names against its
            library.
          </p>
        ) : (
          <form
            className={s.stack}
            onSubmit={(e) => {
              e.preventDefault();
              if (release.trim() && chosen) check.mutate();
            }}
          >
            <div className={s.two}>
              <Field label="Instance">
                {(p) => (
                  <Select {...p} value={chosen} onChange={(e) => setInstance(e.target.value)}>
                    {enabled.map((i) => (
                      <option key={i.id} value={i.id}>
                        {i.name}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
              <Field label="Release name">
                {(p) => (
                  <input
                    {...p}
                    className={ui.input}
                    value={release}
                    maxLength={512}
                    placeholder="Der.Pate.1972.German.DL.1080p.BluRay.x264-GROUP"
                    onChange={(e) => setRelease(e.target.value)}
                  />
                )}
              </Field>
            </div>
            <div className={s.actions}>
              <Button type="submit" busy={check.isPending} disabled={!release.trim() || !chosen}>
                Check
              </Button>
            </div>
          </form>
        )}
        <ErrorText error={check.error} />
        {r && (
          <Alert tone="info" icon="i" role="status">
            <p>{MATCH_TEXT[r.result] ?? r.result}</p>
            {r.item_title && <p>Library item: {r.item_title}</p>}
            {r.renamed && (
              <p>
                Becomes: <code>{r.renamed}</code>
                {r.rewrite === "on"
                  ? ""
                  : r.rewrite === "log"
                    ? " (only recorded, this instance is in look-only mode)"
                    : " (this instance leaves names alone)"}
              </p>
            )}
            {r.reason && <p>Because {SKIP_REASON[r.reason] ?? r.reason}.</p>}
          </Alert>
        )}
      </div>
    </Card>
  );
}

function Items() {
  const instances = useInstances();
  const [instance, setInstance] = useState("");
  const [status, setStatus] = useState("");
  const [text, setText] = useState("");
  const [limit, setLimit] = useState(PAGE);
  const [open, setOpen] = useState<TitleItem | null>(null);
  const list = useTitles({ instance, status, text, limit });
  const names = new Map(instances.data?.map((i) => [i.id, i.name]));
  return (
    <Card aria-label="Library titles">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Library titles</h2>
        <div className={s.two}>
          <Field label="Instance">
            {(p) => (
              <Select
                {...p}
                value={instance}
                onChange={(e) => {
                  setInstance(e.target.value);
                  setLimit(PAGE);
                }}
              >
                <option value="">Every instance</option>
                {instances.data?.map((i) => (
                  <option key={i.id} value={i.id}>
                    {i.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Show">
            {(p) => (
              <Select
                {...p}
                value={status}
                onChange={(e) => {
                  setStatus(e.target.value);
                  setLimit(PAGE);
                }}
              >
                <option value="">All</option>
                <option value="resolved">With an alternative title</option>
                <option value="gap">Without one</option>
              </Select>
            )}
          </Field>
          <Field label="Search">
            {(p) => (
              <input
                {...p}
                className={ui.input}
                value={text}
                maxLength={100}
                data-page-search
                onChange={(e) => {
                  setText(e.target.value);
                  setLimit(PAGE);
                }}
              />
            )}
          </Field>
        </div>
        {list.isPending && <Loading />}
        {list.isError && <ErrorState error={list.error} onRetry={() => void list.refetch()} />}
        {list.data?.items.length === 0 &&
          (instance || status || text.trim() ? (
            <EmptyState title="Nothing matches">Try another search or filter.</EmptyState>
          ) : (
            <EmptyState title="Nothing here">
              Titles appear after an instance has synced its library.
            </EmptyState>
          ))}
        {list.data && list.data.items.length > 0 && (
          <ul className={cx(ui.list, ui.divided)} aria-label="Items">
            {list.data.items.map((it) => (
              <li key={it.id} className={ui.row}>
                <span className={ui.rowMain}>
                  <span className={ui.rowTitle}>
                    {it.title}
                    {it.year ? ` (${it.year})` : ""}
                  </span>
                  <span className={ui.rowMeta}>
                    <Chip tone={it.status === "resolved" ? "ok" : "neutral"}>
                      {it.status === "resolved"
                        ? plural(it.alias_count, "alternative title")
                        : "No alternative title"}
                    </Chip>
                    {it.best_title && <span>{it.best_title}</span>}
                    <span>{names.get(it.instance_id) ?? ""}</span>
                  </span>
                </span>
                <Button onClick={() => setOpen(it)} aria-label={`Titles of ${it.title}`}>
                  Titles
                </Button>
              </li>
            ))}
          </ul>
        )}
        {list.data && list.data.total > list.data.items.length && (
          <div className={s.actions}>
            <Button onClick={() => setLimit(limit + PAGE)}>
              Show more ({list.data.items.length} of {list.data.total})
            </Button>
          </div>
        )}
      </div>
      {open && <AliasesDialog item={open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

function Report() {
  const renames = useRenames();
  const instances = useInstances();
  const names = new Map(instances.data?.map((i) => [i.id, i.name]));
  return (
    <Card aria-label="Recent renames">
      <div className={s.stack}>
        <h2 className={cx(ui.cardTitle, ui.flush)}>Recent renames</h2>
        <p className={ui.hint}>
          The last releases a German title matched. “Would rename” is what an instance in look-only
          mode recorded; nothing was changed.
        </p>
        {renames.isPending && <Loading />}
        {renames.isError && (
          <ErrorState error={renames.error} onRetry={() => void renames.refetch()} />
        )}
        {renames.data?.length === 0 && <p className={ui.muted}>Nothing yet.</p>}
        {renames.data && renames.data.length > 0 && (
          <ul className={cx(ui.list, ui.divided)} aria-label="Renames">
            {renames.data.map((r, i) => (
              <li key={`${r.at}-${i}`} className={ui.row}>
                <span className={ui.rowMain}>
                  <span className={ui.rowMeta}>
                    <Chip tone={r.applied ? "ok" : "info"}>
                      {r.applied ? "Renamed" : "Would rename"}
                    </Chip>
                    <span>{names.get(r.instance_id) ?? ""}</span>
                    <span>{formatRelative(r.at)}</span>
                  </span>
                  <code>{r.original}</code>
                  <code>→ {r.renamed}</code>
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Card>
  );
}

export function TitlesPage() {
  return (
    <>
      <PageHeader
        crumbs={[{ label: "Indexers", to: "/indexers" }]}
        title="Language titles"
        description="German and other titles of your library, so releases named by them are found and recognised."
      />
      <Sources />
      <Tester />
      <Items />
      <Report />
    </>
  );
}
