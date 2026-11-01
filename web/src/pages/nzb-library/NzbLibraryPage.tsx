/**
 * `/nzb-library`: the NZB files saved from a stream, to watch again without a search and without
 * the indexer (docs/specs/nzb-library.md).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { api, baseUrl, unwrap } from "../../api/client";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  buttonClass,
  Card,
  Confirm,
  cx,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  NoMatches,
  PageHeader,
  RelTime,
  Select,
  ui,
} from "../../components/ui";
import { formatBytes, formatCount, NO_VALUE, plural } from "../../lib/format";
import {
  arrange,
  loadFilter,
  NAME_MAX,
  NZB_LIBRARY_KEY,
  saveFilter,
  SORTS,
  type NzbEntry,
  type Sort,
} from "./model";
import s from "./NzbLibrary.module.css";

/** Rows shown at first and added by "Load more". */
const ROWS = 200;

function Rename({ entry, onClose }: { entry: NzbEntry; onClose: () => void }) {
  const queryClient = useQueryClient();
  const [name, setName] = useState(entry.name);
  const text = name.trim();
  const formId = useId();
  const rename = useMutation({
    mutationFn: () =>
      unwrap(
        api.PATCH("/api/v1/nzb-library/{id}", {
          params: { path: { id: entry.id } },
          body: { name: text },
        }),
      ),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (text && !rename.isPending) rename.mutate();
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title="Rename"
      dirty={name !== entry.name}
      busy={rename.isPending}
      footer={
        <>
          <Button disabled={rename.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="submit"
            form={formId}
            variant="primary"
            busy={rename.isPending}
            disabled={!text}
          >
            Save name
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit}>
        <Field label="Name" error={text ? undefined : "Enter a name."}>
          {(props) => (
            <input
              {...props}
              className={ui.input}
              value={name}
              maxLength={NAME_MAX}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        {rename.error && <ErrorText error={rename.error} />}
      </form>
    </Modal>
  );
}

function Row({ entry, onRename }: { entry: NzbEntry; onRename: () => void }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const params = { params: { path: { id: entry.id } } };
  const watch = useMutation({
    mutationFn: () => unwrap(api.POST("/api/v1/nzb-library/{id}/stream", params)),
    onSuccess: (stream) => void navigate(`/watch/${encodeURIComponent(stream.id)}?from=library`),
  });
  return (
    <tr>
      <th scope="row" className={s.name}>
        {entry.name}
      </th>
      <td className={s.wide}>{entry.indexer ?? NO_VALUE}</td>
      <td className={ui.num}>{formatBytes(entry.posted_bytes)}</td>
      <td className={s.wide}>
        <RelTime at={entry.saved_at} empty={NO_VALUE} />
      </td>
      <td className={s.wide}>
        <RelTime at={entry.last_played_at} />
      </td>
      <td className={s.actions}>
        {watch.error && <ErrorText error={watch.error} />}
        <Button
          size="sm"
          variant="primary"
          busy={watch.isPending}
          onClick={() => watch.mutate()}
          aria-label={`Watch ${entry.name}`}
        >
          Watch
        </Button>
        <a
          className={buttonClass("secondary", "sm")}
          href={`${baseUrl()}/api/v1/nzb-library/${entry.id}/download`}
          download
          aria-label={`Download ${entry.name}`}
        >
          Download
        </a>
        <Button size="sm" onClick={onRename} aria-label={`Rename ${entry.name}`}>
          Rename
        </Button>
        <Confirm
          trigger={
            <Button size="sm" variant="danger" aria-label={`Delete ${entry.name}`}>
              Delete
            </Button>
          }
          title="Delete this NZB?"
          description={`${entry.name} leaves the library. You would have to find it on an indexer again.`}
          confirmLabel="Delete"
          onConfirm={async () => {
            await unwrap(api.DELETE("/api/v1/nzb-library/{id}", params));
            await queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
          }}
        />
      </td>
    </tr>
  );
}

export function NzbLibraryPage() {
  const q = useQuery({
    queryKey: NZB_LIBRARY_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/nzb-library", { signal })),
  });
  // Watching one and coming back keeps the place. The sort lives in the address; the filter holds
  // words of release names, so it stays out of it, and out of the browser's history.
  const [params, setParams] = useSearchParams();
  const sort = SORTS.find((o) => o.value === params.get("sort"))?.value ?? "new";
  const [filter, setFilter] = useState(loadFilter);
  const narrow = (v: string) => {
    setFilter(v);
    saveFilter(v);
    setShown(ROWS);
  };
  const [shown, setShown] = useState(ROWS);
  const [renaming, setRenaming] = useState<number | null>(null);

  const entries = q.data ?? [];
  const rows = arrange(entries, filter, sort);
  const editing = entries.find((e) => e.id === renaming);

  let body;
  if (q.error && !q.data) {
    body = <ErrorState error={q.error} onRetry={() => void q.refetch()} />;
  } else if (!q.data) {
    body = <Loading />;
  } else if (entries.length === 0) {
    body = (
      <Card>
        <EmptyState
          title="Nothing saved yet"
          action={
            <Link to="/indexers/search" className={buttonClass()}>
              Go to the manual search
            </Link>
          }
        >
          Play a release from the manual search and press Save NZB on the stream page.
        </EmptyState>
      </Card>
    );
  } else {
    body = (
      <>
        <div className={ui.toolbar} role="toolbar" aria-label="Narrow the list">
          <SearchBox
            id="nzb-library-filter"
            label="Filter by name"
            placeholder="Name contains…"
            value={filter}
            onChange={narrow}
          />
          <label className={ui.inline}>
            <span>Sort</span>
            <Select
              value={sort}
              onChange={(e) => {
                const value = e.target.value as Sort;
                setParams(value === "new" ? {} : { sort: value });
              }}
            >
              {SORTS.map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </Select>
          </label>
          <span className={ui.hint} aria-live="polite">
            {rows.length === entries.length
              ? plural(rows.length, "entry", "entries")
              : `${formatCount(rows.length)} of ${formatCount(entries.length)} entries`}
          </span>
        </div>
        {rows.length === 0 ? (
          <Card>
            <NoMatches onClear={() => narrow("")}>Try fewer words.</NoMatches>
          </Card>
        ) : (
          <div className={ui.tableWrap}>
            <table className={cx(ui.table, s.list)} aria-label="Saved NZB files">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Indexer</th>
                  <th scope="col">Size</th>
                  <th scope="col">Saved</th>
                  <th scope="col">Last watched</th>
                  <th scope="col">
                    <span className="visually-hidden">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.slice(0, shown).map((e) => (
                  <Row key={e.id} entry={e} onRename={() => setRenaming(e.id)} />
                ))}
              </tbody>
            </table>
          </div>
        )}
        {rows.length > shown && (
          <div className={s.more}>
            <Button onClick={() => setShown((n) => n + ROWS)}>Load more</Button>
          </div>
        )}
      </>
    );
  }

  return (
    <>
      <PageHeader
        title="NZB library"
        description="Releases you saved from the stream page. Watching one needs no search and spends none of the indexer's downloads."
      />
      {body}
      {editing && <Rename key={editing.id} entry={editing} onClose={() => setRenaming(null)} />}
    </>
  );
}
