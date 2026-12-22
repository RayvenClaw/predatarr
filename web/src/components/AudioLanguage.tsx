/**
 * Say which language audio without a language tag is, for a movie, a series or one season (SPEC
 * §4.4.1). A tagged track keeps its tag, and the *arr is never changed.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { api, unwrap } from "../api/client";
import { keys, useLanguages } from "../api/queries";
import { plural } from "../lib/format";
import { Button, ErrorText, Field, Modal, Select, ui } from "./ui";

export function AudioLanguageDialog({
  item,
  title,
  season,
  current,
  onClose,
}: {
  /** An item of the title, and of the season when one is given. */
  item: number;
  title: string;
  /** `undefined` for a movie or when the caller has no single season; then only the title is offered. */
  season?: number;
  /** What is set now, to change or undo. */
  current?: { title?: string | null; season?: string | null };
  onClose: (note?: string) => void;
}) {
  const qc = useQueryClient();
  const id = useId();
  const langs = useLanguages();
  const [scope, setScope] = useState<"title" | "season">(current?.season ? "season" : "title");
  const set = current?.[scope] ?? "";
  const [pick, setPick] = useState(set);
  const save = useMutation({
    mutationFn: (language: string | null) =>
      unwrap(
        api.PUT("/api/v1/items/{id}/audio-language", {
          params: { path: { id: item } },
          body: { language, scope },
        }),
      ),
    onSuccess: (r) => {
      for (const key of [keys.items, keys.facets, keys.stats, ["item"], ["stuck"], ["library"]])
        void qc.invalidateQueries({ queryKey: key });
      onClose(r.files === 0 ? "No file changed." : `${plural(r.files, "file")} updated.`);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (pick) save.mutate(pick);
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title="Set the audio language"
      description={`For files of ${title} whose audio names no language. Tagged audio keeps its tag, and files that arrive later count too.`}
      busy={save.isPending}
      footer={
        <>
          <Button disabled={save.isPending} onClick={() => onClose()}>
            Cancel
          </Button>
          {set && (
            <Button busy={save.isPending} onClick={() => save.mutate(null)}>
              Undo
            </Button>
          )}
          <Button
            type="submit"
            form={`${id}-form`}
            variant="primary"
            disabled={!pick || pick === set}
            busy={save.isPending}
          >
            Save
          </Button>
        </>
      }
    >
      <form id={`${id}-form`} onSubmit={submit} noValidate>
        <Field label="The untagged audio is">
          {(p) => (
            <Select {...p} data-autofocus value={pick} onChange={(e) => setPick(e.target.value)}>
              <option value="">Choose…</option>
              {(langs.data ?? []).map((l) => (
                <option key={l.code} value={l.code}>
                  {l.name}
                </option>
              ))}
            </Select>
          )}
        </Field>
        {season !== undefined && (
          <Field label="Applies to">
            {(p) => (
              <Select
                {...p}
                value={scope}
                onChange={(e) => {
                  const next = e.target.value === "season" ? "season" : "title";
                  setScope(next);
                  setPick(current?.[next] ?? pick);
                }}
              >
                <option value="title">The whole series</option>
                <option value="season">
                  {season === 0 ? "Only the specials" : `Only season ${season}`}
                </option>
              </Select>
            )}
          </Field>
        )}
        <p className={ui.hint}>
          Nothing is written to the file or the *arr. A season&apos;s own language wins over the
          series&apos;.
        </p>
        <ErrorText error={save.error} />
      </form>
    </Modal>
  );
}
