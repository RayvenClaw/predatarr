/**
 * Suggested names, folders and posters for saved NZBs (docs/specs/nzb-library.md, Suggestions).
 * The server reads the release names and proposes; nothing changes until the user applies it, and the
 * server works the proposal out again for the entries chosen.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { Button, Checkbox, ErrorText, Loading, Modal, Select, ui } from "../../components/ui";
import { plural } from "../../lib/format";
import { NZB_FOLDERS_KEY, NZB_LIBRARY_KEY } from "./model";
import s from "./NzbLibrary.module.css";

type Suggestion = Schemas["NzbSuggestion"];
type MovieRule = NonNullable<Schemas["NzbSuggestRequest"]["movie_folders"]>;

/** Rows drawn in the list; the rest stay chosen and are counted. */
const SHOWN = 200;

function Proposal({ item }: { item: Suggestion }) {
  return (
    <span className={s.proposal}>
      <span className={s.proposalOld}>{item.name}</span>
      {item.suggested_name && <span className={s.proposalNew}>{item.suggested_name}</span>}
      {item.folder_name && (
        <span className={s.where}>
          {item.folder_id === null ? "New folder: " : "Folder: "}
          {item.folder_name}
        </span>
      )}
      {item.poster_title_id !== null && <span className={s.where}>Poster from the library</span>}
    </span>
  );
}

/** `ids`: the entries to look at; leave out for the whole library. */
export function SuggestDialog({ ids, onClose }: { ids?: number[]; onClose: () => void }) {
  const queryClient = useQueryClient();
  const [movies, setMovies] = useState<MovieRule>("none");
  const [rename, setRename] = useState(true);
  const [folders, setFolders] = useState(true);
  const [posters, setPosters] = useState(true);
  const [off, setOff] = useState<ReadonlySet<number>>(new Set());
  const preview = useQuery({
    // Its own root: under the library's key every reload or cancel of the list would hit it too.
    queryKey: ["nzb-suggest", ids ?? "all", movies],
    queryFn: ({ signal }) =>
      unwrap(
        api.POST("/api/v1/nzb-library/suggest", {
          body: { ids: ids ?? null, movie_folders: movies },
          signal,
        }),
      ),
    staleTime: 0,
    gcTime: 0,
  });
  const apply = useMutation({
    mutationFn: (chosen: number[]) =>
      unwrap(
        api.POST("/api/v1/nzb-library/suggest/apply", {
          body: { ids: chosen, movie_folders: movies, rename, folders, posters },
        }),
      ),
    // Also after a failure: the server may have applied part of it (one change at a time) before
    // the request timed out.
    onSettled: async () => {
      await queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
      await queryClient.invalidateQueries({ queryKey: NZB_FOLDERS_KEY });
    },
  });
  const items = preview.data?.items ?? [];
  // Only what an enabled kind would change counts as a change.
  const acts = (i: Suggestion) =>
    (rename && i.suggested_name !== null) ||
    (folders && i.folder_name !== null) ||
    (posters && i.poster_title_id !== null);
  const chosen = items.filter((i) => !off.has(i.id) && acts(i)).map((i) => i.id);
  const result = apply.data;
  const toggle = (id: number, on: boolean) =>
    setOff((prev) => {
      const next = new Set(prev);
      if (on) next.delete(id);
      else next.add(id);
      return next;
    });
  return (
    <Modal
      open
      wide
      onOpenChange={(open) => !open && onClose()}
      title={ids?.length === 1 ? "Suggested name and folder" : "Suggested names and folders"}
      description="Read from the release names. Nothing changes until you apply it."
      busy={apply.isPending}
      footer={
        result ? (
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        ) : (
          <>
            <Button disabled={apply.isPending} onClick={onClose}>
              Cancel
            </Button>
            <Button
              variant="primary"
              busy={apply.isPending}
              disabled={chosen.length === 0}
              onClick={() => apply.mutate(chosen)}
            >
              {chosen.length > 0
                ? `Apply to ${plural(chosen.length, "entry", "entries")}`
                : "Apply"}
            </Button>
          </>
        )
      }
    >
      {result ? (
        <p role="status">
          {plural(result.renamed, "entry", "entries")} renamed,{" "}
          {plural(result.moved, "entry", "entries")} filed
          {result.folders_created > 0 &&
            ` (${plural(result.folders_created, "new folder", "new folders")})`}
          , {plural(result.posters, "poster", "posters")} set
          {result.skipped > 0 && `; ${result.skipped} could not be done`}.
        </p>
      ) : (
        <>
          <div className={s.suggestOptions} role="group" aria-label="What to apply">
            <Checkbox label="Clean names" checked={rename} onChange={setRename} />
            <Checkbox
              label="File into folders"
              hint="One folder per series, for what is still in Unsorted."
              checked={folders}
              onChange={setFolders}
            />
            <Checkbox
              label="Posters from the library"
              hint="Only for entries with no poster, when a title of the Library page matches."
              checked={posters}
              onChange={setPosters}
            />
            <label className={ui.inline}>
              <span>Movies</span>
              <Select value={movies} onChange={(e) => setMovies(e.target.value as MovieRule)}>
                <option value="none">Stay where they are</option>
                <option value="year">One folder per year</option>
              </Select>
            </label>
          </div>
          {preview.isPending && <Loading />}
          {preview.error && <ErrorText error={preview.error} />}
          {preview.data && items.length === 0 && (
            <p role="status">Nothing to suggest: the names are clean and filed already.</p>
          )}
          {items.length > 0 && (
            <>
              <ul className={s.proposals} aria-label="Suggestions">
                {items.slice(0, SHOWN).map((i) => (
                  <li key={i.id}>
                    <Checkbox
                      label={<Proposal item={i} />}
                      checked={!off.has(i.id) && acts(i)}
                      disabled={!acts(i)}
                      onChange={(on) => toggle(i.id, on)}
                    />
                  </li>
                ))}
              </ul>
              {items.length > SHOWN && (
                <p className={ui.hint}>and {items.length - SHOWN} more, chosen like the rest.</p>
              )}
            </>
          )}
          {apply.error && <ErrorText error={apply.error} />}
        </>
      )}
    </Modal>
  );
}
