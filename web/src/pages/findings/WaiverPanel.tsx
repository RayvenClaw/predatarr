/**
 * What the hunt leaves alone for one item (SPEC §4.4): problem kinds it stops hunting for good,
 * and the current file accepted as it is until the file changes.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { keys, type ItemDetail } from "../../api/queries";
import { Button, Checkbox, ErrorText, Field, ui } from "../../components/ui";
import { oneLine, REASON_MAX } from "./actions";

const KINDS = [
  { id: "quality", label: "Stop hunting quality" },
  { id: "audio", label: "Stop hunting audio" },
  { id: "subtitle", label: "Stop hunting subtitles" },
] as const;

export function WaiverPanel({ detail }: { detail: ItemDetail }) {
  const qc = useQueryClient();
  const id = detail.item.id;
  const waiver = detail.waiver;
  const [kinds, setKinds] = useState<string[]>(waiver?.kinds ?? []);
  const [accept, setAccept] = useState(waiver?.accepted_file ?? false);
  const [note, setNote] = useState(waiver?.note ?? "");
  const hasFile = detail.file != null;
  const done = () => {
    for (const key of [keys.items, keys.facets, keys.item(id), keys.stats])
      void qc.invalidateQueries({ queryKey: key });
  };
  const save = useMutation({
    mutationFn: () =>
      unwrap(
        api.PUT("/api/v1/items/{id}/waiver", {
          params: { path: { id } },
          // The PUT replaces the whole waiver, so the note goes back with it.
          body: { kinds, accept_file: accept, note: oneLine(note) || undefined },
        }),
      ),
    onSuccess: done,
  });
  const clear = useMutation({
    mutationFn: () => unwrap(api.DELETE("/api/v1/items/{id}/waiver", { params: { path: { id } } })),
    onSuccess: () => {
      setKinds([]);
      setAccept(false);
      setNote("");
      done();
    },
  });
  const unchanged =
    accept === (waiver?.accepted_file ?? false) &&
    oneLine(note) === (waiver?.note ?? "") &&
    [...kinds].sort().join() === [...(waiver?.kinds ?? [])].sort().join();
  const busy = save.isPending || clear.isPending;
  // A person's waiver has no room for Bazarr's file confirmation: saving one without accepting
  // the file ends it.
  const dropsBazarr = waiver?.file_source === "bazarr" && !accept && !unchanged;
  const noteError = note.length > REASON_MAX ? `At most ${REASON_MAX} characters.` : undefined;

  return (
    <div>
      {waiver?.file_source === "bazarr" && (
        <p className={ui.muted}>
          Bazarr has the wanted subtitles for this file; the *arr data could not show them. This
          holds until the file changes.
        </p>
      )}
      {KINDS.map((k) => (
        <Checkbox
          key={k.id}
          label={k.label}
          checked={kinds.includes(k.id)}
          disabled={busy}
          onChange={(on) => setKinds(on ? [...kinds, k.id] : kinds.filter((x) => x !== k.id))}
        />
      ))}
      <Checkbox
        label="Accept this file"
        hint="Fine as it is. It holds until the file changes, then the item is judged again."
        checked={accept}
        disabled={busy || !hasFile}
        onChange={setAccept}
      />
      <Field
        label="Note (optional)"
        hint={`${note.length} / ${REASON_MAX} characters`}
        error={noteError}
      >
        {(p) => (
          <input
            {...p}
            className={ui.input}
            type="text"
            maxLength={REASON_MAX}
            value={note}
            disabled={busy}
            onChange={(e) => setNote(e.target.value)}
          />
        )}
      </Field>
      {dropsBazarr && (
        <p className={ui.muted}>
          Saving replaces Bazarr's confirmation: the subtitles are judged from the *arr data again
          unless you stop hunting subtitles or accept the file.
        </p>
      )}
      <div className={ui.actions}>
        <Button
          size="sm"
          busy={save.isPending}
          disabled={busy || unchanged || noteError !== undefined}
          onClick={() => save.mutate()}
        >
          Save
        </Button>
        {waiver && (
          <Button
            size="sm"
            variant="ghost"
            busy={clear.isPending}
            disabled={busy}
            onClick={() => clear.mutate()}
          >
            Remove
          </Button>
        )}
      </div>
      <ErrorText error={save.error ?? clear.error} />
    </div>
  );
}
