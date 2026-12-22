/**
 * Every moment the viewer saved (docs/specs/moments.md), newest first: a press plays its video from
 * there. An admin's page and a viewer's alike.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { MapPin, Pencil, Trash2 } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../../api/client";
import { SearchBox } from "../../components/SearchBox";
import {
  Button,
  buttonClass,
  Confirm,
  EmptyState,
  ErrorState,
  ErrorText,
  Field,
  Loading,
  Modal,
  NoMatches,
  PageHeader,
  RelTime,
  ui,
} from "../../components/ui";
import { posterUrl } from "../nzb-library/Poster";
import { clock } from "../watch/chapters";
import { deleteMoment, MOMENTS_KEY, NOTE_MAX, saveNote } from "../watch/moments";
import s from "./Moments.module.css";

type Listed = Schemas["ListedMoment"];

/** Rows shown at first and added by "Show more". */
const SHOWN = 100;

const baseName = (path: string) => path.split("/").at(-1) ?? path;

/** Whether every word of `q` is in the note or a name. */
export function matches(m: Listed, q: string): boolean {
  const text = `${m.note} ${m.name} ${m.video ?? ""}`.toLowerCase();
  return q
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.includes(word));
}

function NoteDialog({ moment, onClose }: { moment: Listed; onClose: () => void }) {
  const queryClient = useQueryClient();
  const [note, setNote] = useState(moment.note);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await saveNote(moment.id, note.trim());
      await queryClient.invalidateQueries({ queryKey: MOMENTS_KEY });
      onClose();
    } catch (e) {
      setError(e);
      setBusy(false);
    }
  };
  return (
    <Modal
      open
      onOpenChange={(open) => !open && onClose()}
      title="Change the note"
      description={`${moment.name}, at ${clock(moment.at_ms / 1000)}`}
      busy={busy}
      dirty={note !== moment.note}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="moment-note" busy={busy}>
            Save
          </Button>
        </>
      }
    >
      <form
        id="moment-note"
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy) void save();
        }}
      >
        <Field label="Note">
          {(p) => (
            <input
              {...p}
              data-autofocus
              className={ui.input}
              maxLength={NOTE_MAX}
              autoComplete="off"
              value={note}
              onChange={(e) => setNote(e.target.value)}
            />
          )}
        </Field>
      </form>
      <ErrorText error={error} />
    </Modal>
  );
}

function Row({ moment }: { moment: Listed }) {
  const queryClient = useQueryClient();
  const [open, setOpen] = useState<"note" | "delete" | null>(null);
  const at = clock(moment.at_ms / 1000);
  const poster = posterUrl({
    id: moment.library_id,
    poster_version: moment.poster_version ?? null,
  });
  const where = moment.video ? baseName(moment.video) : moment.name;
  return (
    <li className={s.row}>
      <Link
        className={s.go}
        to={`/watch/library/${moment.library_id}?from=moments&moment=${moment.id}`}
      >
        {poster ? (
          <img className={s.poster} src={poster} alt="" loading="lazy" decoding="async" />
        ) : (
          <span className={s.poster}>
            <MapPin size={18} aria-hidden="true" />
          </span>
        )}
        <span className={s.text}>
          <span className={s.note}>
            <span className={s.at}>{at}</span> {moment.note || "No note"}
          </span>
          <span className={s.name}>{where}</span>
        </span>
      </Link>
      <span className={s.when}>
        <RelTime at={moment.created_at} />
      </span>
      <Button
        size="sm"
        variant="ghost"
        aria-label={`Change the note at ${at} in ${where}`}
        onClick={() => setOpen("note")}
      >
        <Pencil size={16} aria-hidden="true" />
      </Button>
      <Button
        size="sm"
        variant="ghost"
        aria-label={`Delete the moment at ${at} in ${where}`}
        onClick={() => setOpen("delete")}
      >
        <Trash2 size={16} aria-hidden="true" />
      </Button>
      {open === "note" && <NoteDialog moment={moment} onClose={() => setOpen(null)} />}
      <Confirm
        shown={open === "delete"}
        onHide={() => setOpen(null)}
        title="Delete this moment?"
        description={`${at} in ${where}. The video stays in the library.`}
        confirmLabel="Delete"
        onConfirm={async () => {
          await deleteMoment(moment.id);
          await queryClient.invalidateQueries({ queryKey: MOMENTS_KEY });
        }}
      />
    </li>
  );
}

export function MomentsPage() {
  const [q, setQ] = useState("");
  const [shown, setShown] = useState(SHOWN);
  const moments = useQuery({
    queryKey: MOMENTS_KEY,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/moments", { signal })),
    // Saved in the player, on this device or another.
    refetchOnMount: "always",
  });
  const found = (moments.data ?? []).filter((m) => matches(m, q.trim()));
  let body;
  if (moments.isPending) body = <Loading />;
  else if (!moments.data)
    body = (
      <ErrorState
        title="Could not load your moments"
        error={moments.error}
        onRetry={() => void moments.refetch()}
      />
    );
  else if (moments.data.length === 0)
    body = (
      <EmptyState
        title="No moments yet"
        action={
          <Link className={buttonClass()} to="/nzb-library">
            Open the library
          </Link>
        }
      >
        While you watch, press the pin in the player&apos;s control bar to save the spot with a
        note.
      </EmptyState>
    );
  else
    body = (
      <>
        <div className={ui.toolbar}>
          <SearchBox
            id="moments-search"
            label="Search your moments"
            placeholder="Search notes and names…"
            value={q}
            onChange={(next) => {
              setShown(SHOWN);
              setQ(next);
            }}
          />
        </div>
        {found.length === 0 ? (
          <NoMatches onClear={() => setQ("")} />
        ) : (
          <ul className={s.list} aria-label="Moments">
            {found.slice(0, shown).map((m) => (
              <Row key={m.id} moment={m} />
            ))}
          </ul>
        )}
        {found.length > shown && (
          <div className={ui.loadMore}>
            <Button onClick={() => setShown(shown + SHOWN)}>Show more</Button>
          </div>
        )}
      </>
    );
  return (
    <>
      <PageHeader title="Moments" description="Spots you saved in videos. Only you see them." />
      {body}
    </>
  );
}
