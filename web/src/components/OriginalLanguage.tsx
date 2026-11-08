/**
 * Set or clear a movie's or series' original language in predatarr (SPEC §4.4), for when the
 * *arr reports it wrong or as Unknown. The *arr is never changed.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../api/client";
import { keys, languageName, useLanguages } from "../api/queries";
import { Button, ErrorText, Select, ui } from "./ui";

/** Where the change goes: an item (its movie or series) or a library title. */
export type OriginalTarget = { item: number } | { title: number };

export function OriginalLanguage({
  target,
  override,
  series,
}: {
  target: OriginalTarget;
  /** The language set in predatarr, if any. */
  override: string | null | undefined;
  /** It applies to a whole series, not one episode. */
  series: boolean;
}) {
  const qc = useQueryClient();
  const langs = useLanguages();
  const [editing, setEditing] = useState(false);
  const [pick, setPick] = useState(override ?? "");
  const save = useMutation({
    mutationFn: (language: string | null) => {
      const body = { language };
      return "item" in target
        ? unwrap(
            api.PUT("/api/v1/items/{id}/original-language", {
              params: { path: { id: target.item } },
              body,
            }),
          )
        : unwrap(
            api.PUT("/api/v1/library/{id}/original-language", {
              params: { path: { id: target.title } },
              body,
            }),
          );
    },
    onSuccess: () => {
      setEditing(false);
      for (const key of [keys.items, keys.facets, ["item"], ["library-title"], ["library"]])
        void qc.invalidateQueries({ queryKey: key });
    },
  });
  const scope = series ? "the whole series" : "this movie";

  if (!editing)
    return (
      <span className={ui.inlineWrap}>
        {override && (
          <span className={ui.muted}>
            Set here: {languageName(langs.data, override)}, for {scope}.
          </span>
        )}
        <span className={ui.ghostRow}>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              // Start from what is set now: a choice left by Cancel, or set before a change made
              // elsewhere, would be stale.
              setPick(override ?? "");
              setEditing(true);
            }}
          >
            {override ? "Change" : "Correct it"}
          </Button>
          {override && (
            <Button
              size="sm"
              variant="ghost"
              busy={save.isPending}
              onClick={() => save.mutate(null)}
            >
              Use the *arr&apos;s
            </Button>
          )}
        </span>
        {save.isError && <ErrorText error={save.error} />}
      </span>
    );
  return (
    <span className={ui.inlineWrap}>
      <label className={ui.inlineWrap}>
        <span>Original language for {scope}</span>
        <Select value={pick} onChange={(e) => setPick(e.target.value)}>
          <option value="">Choose…</option>
          {(langs.data ?? []).map((l) => (
            <option key={l.code} value={l.code}>
              {l.name}
            </option>
          ))}
        </Select>
      </label>
      <Button
        size="sm"
        variant="primary"
        disabled={!pick}
        busy={save.isPending}
        onClick={() => save.mutate(pick)}
      >
        Save
      </Button>
      <Button size="sm" variant="ghost" onClick={() => setEditing(false)}>
        Cancel
      </Button>
      {save.isError && <ErrorText error={save.error} />}
    </span>
  );
}
