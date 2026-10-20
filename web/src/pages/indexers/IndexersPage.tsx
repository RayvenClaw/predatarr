import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import {
  Button,
  buttonClass,
  Card,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  Loading,
  PageHeader,
  type Tone,
  ui,
} from "../../components/ui";
import { formatRelative } from "../../lib/format";
import { IndexerForm } from "./IndexerForm";
import { LinkDialog } from "./LinkDialog";
import { indexerKeys, INDEXER_ERROR, STATE_TEXT, useIndexers, type Indexer } from "./queries";
import s from "./Indexers.module.css";

const STATE_TONE: Record<string, Tone> = { ok: "ok", degraded: "warn", disabled: "danger" };

function IndexerRow({
  ix,
  onEdit,
  onLinks,
}: {
  ix: Indexer;
  onEdit: () => void;
  onLinks: () => void;
}) {
  const qc = useQueryClient();
  const remove = useMutation({
    mutationFn: () =>
      unwrap(api.DELETE("/api/v1/indexers/{id}", { params: { path: { id: ix.id } } })),
    onSuccess: () => void qc.invalidateQueries({ queryKey: indexerKeys.all }),
  });
  const used = ix.links.filter((l) => l.enabled).length;
  return (
    <li>
      <Card>
        <div className={ui.row}>
          <div className={ui.rowMain}>
            <h2 className={ui.rowTitle}>{ix.name}</h2>
            <span className={ui.rowMeta}>
              <Chip tone="outline">{ix.protocol === "usenet" ? "Usenet" : "Torrent"}</Chip>
              <Chip tone={ix.enabled ? (STATE_TONE[ix.state] ?? "neutral") : "neutral"}>
                {ix.enabled ? (STATE_TEXT[ix.state] ?? ix.state) : "Switched off"}
              </Chip>
              <span className={ui.hint}>
                Used by {used} {used === 1 ? "instance" : "instances"}
              </span>
            </span>
            <span className={ui.hint}>{ix.base_url}</span>
            {ix.last_error && (
              <span role="status" className={ui.fieldError}>
                {INDEXER_ERROR[ix.last_error] ?? ix.last_error}
                {ix.backoff_until ? ` Retrying ${formatRelative(ix.backoff_until)}.` : ""}
              </span>
            )}
            <span className={ui.hint}>
              Today: {ix.queries_today}
              {ix.queries_per_day ? ` of ${ix.queries_per_day}` : ""} queries · {ix.grabs_today}
              {ix.grabs_per_day ? ` of ${ix.grabs_per_day}` : ""} downloads
              {ix.proxy_url_set ? " · through a proxy" : ""}
            </span>
            {ix.last_ok_at && (
              <span className={ui.hint}>Last answered {formatRelative(ix.last_ok_at)}</span>
            )}
          </div>
          <div className={s.actions}>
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
              description="Its cached answers and links are removed. predatarr removes its entries from the instances on the next sync."
              confirmLabel="Delete indexer"
              onConfirm={() => remove.mutateAsync()}
            />
          </div>
        </div>
      </Card>
    </li>
  );
}

export function IndexersPage() {
  const list = useIndexers();
  const [editing, setEditing] = useState<Indexer | "new" | null>(null);
  const [linking, setLinking] = useState<number | null>(null);
  const linked = list.data?.find((i) => i.id === linking);

  return (
    <>
      <PageHeader
        title="Indexers"
        description="The Newznab and Torznab indexers predatarr proxies and caches for your instances."
        actions={
          <>
            <Link className={buttonClass()} to="/indexers/import">
              Import from Prowlarr
            </Link>
            <Button variant="primary" onClick={() => setEditing("new")}>
              <span aria-hidden="true">+</span> Add indexer
            </Button>
          </>
        }
      />
      {list.isPending && <Loading />}
      {list.isError && <ErrorState error={list.error} onRetry={() => void list.refetch()} />}
      {list.data?.length === 0 && (
        <Card>
          <EmptyState
            title="No indexers yet"
            action={
              <Button variant="primary" onClick={() => setEditing("new")}>
                Add indexer
              </Button>
            }
          >
            Add one, link it to an instance, then let the <Link to="/indexers/sync">sync page</Link>{" "}
            put it there.
          </EmptyState>
        </Card>
      )}
      {list.data && list.data.length > 0 && (
        <ul className={ui.list} aria-label="Indexer list">
          {list.data.map((ix) => (
            <IndexerRow
              key={ix.id}
              ix={ix}
              onEdit={() => setEditing(ix)}
              onLinks={() => setLinking(ix.id)}
            />
          ))}
        </ul>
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
