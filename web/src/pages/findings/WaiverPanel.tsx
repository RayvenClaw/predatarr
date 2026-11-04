/**
 * What the hunt leaves alone for one item (SPEC §4.4): problem kinds it stops hunting for good,
 * and the current file accepted as it is until the file changes.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { keys, type ItemDetail } from "../../api/queries";
import { Button, Checkbox, ErrorText, ui } from "../../components/ui";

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
          body: { kinds, accept_file: accept },
        }),
      ),
    onSuccess: done,
  });
  const clear = useMutation({
    mutationFn: () => unwrap(api.DELETE("/api/v1/items/{id}/waiver", { params: { path: { id } } })),
    onSuccess: () => {
      setKinds([]);
      setAccept(false);
      done();
    },
  });
  const unchanged =
    accept === (waiver?.accepted_file ?? false) &&
    [...kinds].sort().join() === [...(waiver?.kinds ?? [])].sort().join();
  const busy = save.isPending || clear.isPending;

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
      <div className={ui.actions}>
        <Button
          size="sm"
          busy={save.isPending}
          disabled={busy || unchanged}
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
