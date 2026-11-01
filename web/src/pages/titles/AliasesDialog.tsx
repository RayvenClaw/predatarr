import { useMutation, useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, unwrap } from "../../api/client";
import {
  Button,
  Chip,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  ui,
  cx,
} from "../../components/ui";
import {
  ALIAS_SOURCE,
  titleKeys,
  useTitle,
  type TitleDetail,
  type TitleItem,
  type TitleList,
} from "./queries";
import s from "./Titles.module.css";

/** One title's language titles: what the sources found, and the user's own and blocks. */
export function AliasesDialog({ item, onClose }: { item: TitleItem; onClose: () => void }) {
  const qc = useQueryClient();
  const detail = useTitle(item.id);
  const [text, setText] = useState("");
  /**
   * The answer is the item's whole detail, so it replaces the cached one and patches the item's
   * row in place. Invalidating every "titles" query instead refetched each loaded page of the
   * list, one after another, plus the renames, which an alias does not change.
   */
  const applied = (d: TitleDetail) => {
    qc.setQueryData(titleKeys.detail(item.id), d);
    qc.setQueriesData<InfiniteData<TitleList>>({ queryKey: titleKeys.lists }, (old) =>
      old
        ? {
            ...old,
            pages: old.pages.map((p) => ({
              ...p,
              items: p.items.map((it) =>
                it.id === d.id
                  ? {
                      ...it,
                      alias_count: d.alias_count,
                      best_title: d.best_title,
                      status: d.status,
                    }
                  : it,
              ),
            })),
          }
        : old,
    );
    // The coverage tiles count resolved items.
    void qc.invalidateQueries({ queryKey: titleKeys.sources });
  };
  const add = useMutation({
    mutationFn: (title: string) =>
      unwrap(
        api.POST("/api/v1/titles/{id}/aliases", {
          params: { path: { id: item.id } },
          body: { title },
        }),
      ),
    onSuccess: (d) => {
      setText("");
      applied(d);
    },
  });
  const remove = useMutation({
    mutationFn: (aliasId: number) =>
      unwrap(
        api.DELETE("/api/v1/titles/{id}/aliases/{alias_id}", {
          params: { path: { id: item.id, alias_id: aliasId } },
        }),
      ),
    onSuccess: applied,
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (text.trim()) add.mutate(text.trim());
  };
  return (
    <Modal
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Titles of ${item.title}`}
      description="Releases named by any of these are matched to this title. Block one that matches wrongly, so the next update does not bring it back."
      dirty={text !== ""}
    >
      {detail.isPending && <Loading />}
      {detail.isError && (
        <ErrorState
          title="Could not load the titles"
          error={detail.error}
          onRetry={() => void detail.refetch()}
        />
      )}
      {detail.data?.aliases.length === 0 && <EmptyState title="No language titles yet" />}
      {!!detail.data?.aliases.length && (
        <ul className={cx(ui.list, ui.divided)} aria-label="Titles">
          {detail.data.aliases.map((a) => (
            <li key={a.id} className={ui.row}>
              <span className={ui.rowMain}>
                <span className={cx(ui.rowTitle, a.blocked && s.blocked)}>{a.title}</span>
                <span className={ui.rowMeta}>
                  <Chip tone="outline">{ALIAS_SOURCE[a.source] ?? a.source}</Chip>
                  {a.role === "original" && <Chip tone="neutral">Original title</Chip>}
                  {a.region && <Chip tone="neutral">{a.region}</Chip>}
                  {a.blocked && <Chip tone="warn">Blocked</Chip>}
                </span>
              </span>
              <Confirm
                trigger={
                  <Button
                    size="sm"
                    aria-label={`${a.blocked ? "Lift block on" : a.source === "manual" ? "Delete" : "Block"} ${a.title}`}
                  >
                    {a.blocked ? "Lift block" : a.source === "manual" ? "Delete" : "Block"}
                  </Button>
                }
                title={
                  a.blocked
                    ? "Lift this block?"
                    : a.source === "manual"
                      ? "Delete this title?"
                      : "Block this title?"
                }
                description={
                  a.blocked
                    ? "The title is used again."
                    : a.source === "manual"
                      ? "It is no longer used."
                      : "No release is matched by it for this title, whichever source has it."
                }
                confirmLabel={a.blocked ? "Lift block" : a.source === "manual" ? "Delete" : "Block"}
                // Lifting a block destroys nothing; it undoes one.
                confirmVariant={a.blocked ? "primary" : "danger"}
                onConfirm={() => remove.mutateAsync(a.id)}
              />
            </li>
          ))}
        </ul>
      )}
      <form onSubmit={submit} className={s.stack}>
        <Field
          label="Add a title"
          hint="As a release would carry it, for example the English title."
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              value={text}
              maxLength={200}
              onChange={(e) => setText(e.target.value)}
            />
          )}
        </Field>
        <ErrorText error={add.error} />
        <div className={s.actions}>
          <Button type="submit" variant="primary" busy={add.isPending} disabled={!text.trim()}>
            Add title
          </Button>
        </div>
      </form>
    </Modal>
  );
}
