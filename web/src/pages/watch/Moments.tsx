/**
 * Moments in the player (docs/specs/moments.md): a pin on the seek bar for each spot the viewer
 * saved, its note over the pointer, and a button in the control bar that saves the spot that plays
 * and lists the others. All of it sits in the skin's own controls (BarControls), so it is there in
 * full screen too. Notes are shown as text, never as markup.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { api, errorMessage, unwrap } from "../../api/client";
import { NZB_LIBRARY_KEY } from "../nzb-library/model";
import { BarButton, BarHead, BarIcon, useBarMenu, useBarSlot } from "./BarControls";
import { clock } from "./chapters";
import {
  byTime,
  deleteMoment,
  momentNear,
  MOMENTS_KEY,
  momentsKey,
  NOTE_MAX,
  pinAt,
  saveNote,
  type Moment,
} from "./moments";
import { streamKey, type StreamInfo } from "./stream";
import s from "./Watch.module.css";

/** One press moves the spot about to be saved by this much: a viewer presses after the fact. */
const NUDGE_S = 5;
/** How long the player says that a moment was saved. */
const SAID_MS = 4_000;
/** A press that moves further than this drags the seek bar. */
const DRAG_PX = 3;

/** A keyboard comes up over half a phone when a field takes the focus. */
const typesAtOnce = () => window.matchMedia("(pointer: fine)").matches;

/** The pins on the seek bar, and the note of the one the pointer is at, in the skin's own preview. */
export function MomentPins({
  moments,
  duration,
  onSeek,
}: {
  moments: readonly Moment[];
  duration: number;
  onSeek: (seconds: number) => void;
}) {
  const pins = useBarSlot("pins");
  const label = useBarSlot("pinNote");
  const [near, setNear] = useState<number | null>(null);
  const shown = duration > 0 ? moments : [];

  // The pins take no pointer themselves: the bar under them must still drag, and its handle stands on
  // a pin right after a jump to it. The bar is listened to instead: a press in reach of a pin goes
  // to its exact spot.
  useEffect(() => {
    const bar = pins?.parentElement;
    if (!bar || !(duration > 0) || moments.length === 0) return;
    let pressed: number | null = null;
    let jump: ReturnType<typeof setTimeout> | undefined;
    const under = (e: PointerEvent) => {
      const r = bar.getBoundingClientRect();
      return momentNear(moments, duration, e.clientX - r.left, r.width);
    };
    const move = (e: PointerEvent) => {
      if (pressed !== null && Math.abs(e.clientX - pressed) >= DRAG_PX) pressed = null;
      setNear(under(e)?.id ?? null);
    };
    const down = (e: PointerEvent) => {
      pressed = e.button === 0 ? e.clientX : null;
      setNear(under(e)?.id ?? null);
    };
    const up = (e: PointerEvent) => {
      const m = pressed === null ? undefined : under(e);
      pressed = null;
      if (e.pointerType !== "mouse") setNear(null);
      // After the skin's own seek to the pixel, which this same event sets off.
      if (m) jump = setTimeout(() => onSeek(m.at_ms / 1000));
    };
    const leave = () => setNear(null);
    const heard = { pointermove: move, pointerdown: down, pointerup: up } as const;
    for (const [name, on] of Object.entries(heard))
      bar.addEventListener(name, on as (e: Event) => void);
    bar.addEventListener("pointerleave", leave);
    bar.addEventListener("pointercancel", leave);
    return () => {
      clearTimeout(jump);
      for (const [name, on] of Object.entries(heard))
        bar.removeEventListener(name, on as (e: Event) => void);
      bar.removeEventListener("pointerleave", leave);
      bar.removeEventListener("pointercancel", leave);
    };
  }, [pins, moments, duration, onSeek]);

  const at = shown.find((m) => m.id === near);
  return (
    <>
      {pins &&
        createPortal(
          // For the eye only: the list behind the button has them all by name.
          shown.map((m) => (
            <span
              key={m.id}
              className={s.pin}
              data-near={m.id === near}
              aria-hidden="true"
              style={{ left: `${pinAt(m, duration)}%` }}
            />
          )),
          pins,
        )}
      {label &&
        at &&
        createPortal(<span className={s.pinNote}>{at.note || "Saved moment"}</span>, label)}
    </>
  );
}

function NoteField({
  label,
  value,
  first,
  onChange,
}: {
  label: string;
  value: string;
  /** Takes the focus when it appears. */
  first: boolean;
  onChange: (note: string) => void;
}) {
  return (
    <input
      className={s.momentInput}
      data-first={first || undefined}
      // eslint-disable-next-line jsx-a11y/no-autofocus
      autoFocus={first}
      aria-label={label}
      placeholder="Note (optional)"
      maxLength={NOTE_MAX}
      autoComplete="off"
      enterKeyHint="done"
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

/** One saved moment: a press goes there; its note can be changed and it can be deleted. */
function Row({
  moment,
  onGo,
  onNote,
  onDelete,
}: {
  moment: Moment;
  onGo: () => void;
  onNote: (note: string) => Promise<unknown>;
  onDelete: () => Promise<unknown>;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const at = clock(moment.at_ms / 1000);
  const run = (work: Promise<unknown>) => {
    setBusy(true);
    // The list says what went wrong.
    void work
      .then(() => setDraft(null))
      .catch(() => {})
      .finally(() => setBusy(false));
  };
  if (draft !== null) {
    return (
      <li>
        <form
          className={s.momentForm}
          onSubmit={(e) => {
            e.preventDefault();
            run(onNote(draft.trim()));
          }}
        >
          <NoteField label={`Note at ${at}`} value={draft} first onChange={setDraft} />
          <button type="submit" className={s.momentBtn} data-primary="" disabled={busy}>
            Save
          </button>
          <button type="button" className={s.momentBtn} onClick={() => setDraft(null)}>
            Cancel
          </button>
        </form>
      </li>
    );
  }
  if (asking) {
    return (
      <li className={s.momentRow}>
        <span className={s.momentAsk}>Delete the moment at {at}?</span>
        <button
          type="button"
          className={s.momentBtn}
          disabled={busy}
          onClick={() => run(onDelete())}
        >
          Delete
        </button>
        <button type="button" className={s.momentBtn} autoFocus onClick={() => setAsking(false)}>
          Keep
        </button>
      </li>
    );
  }
  return (
    <li className={s.momentRow}>
      <button type="button" className={s.barItem} data-moment="" onClick={onGo}>
        <span className={s.chapterStart}>{at}</span>{" "}
        <span className={s.barItemName}>
          {moment.note || <span className={s.barItemHint}>No note</span>}
        </span>
      </button>
      <button
        type="button"
        className={s.momentTool}
        aria-label={`Change the note at ${at}`}
        onClick={() => setDraft(moment.note)}
      >
        <BarIcon>
          <path d="M4 20l1-4.5L16.5 4a2 2 0 0 1 3 0l.5.5a2 2 0 0 1 0 3L8.5 19 4 20z" />
        </BarIcon>
      </button>
      <button
        type="button"
        className={s.momentTool}
        aria-label={`Delete the moment at ${at}`}
        onClick={() => setAsking(true)}
      >
        <BarIcon>
          <path d="M5 7h14M10 7V4.5h4V7M7 7l.8 12.5h8.4L17 7" />
        </BarIcon>
      </button>
    </li>
  );
}

export function Moments({
  id,
  video,
  libraryId,
  at,
  duration,
  onSeek,
  onOpenChange,
}: {
  /** The stream. */
  id: string;
  /** The `resume_key` of the video that plays. */
  video: string;
  /** The library entry; without one the first moment saves the release there. */
  libraryId: number | null | undefined;
  at: number;
  duration: number;
  onSeek: (seconds: number) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const queryClient = useQueryClient();
  const menu = useId();
  const key = momentsKey(id, video);
  const saved = useQuery({
    queryKey: key,
    queryFn: ({ signal }) =>
      unwrap(api.GET("/api/v1/stream/{id}/moments", { params: { path: { id } }, signal })),
    enabled: libraryId != null,
  });
  const moments = saved.data ?? [];

  // The spot about to be saved: where the film was when the button was pressed.
  const [spot, setSpot] = useState(0);
  const [note, setNote] = useState("");
  const [error, setError] = useState<unknown>(null);
  const [said, setSaid] = useState<string | null>(null);
  useEffect(() => {
    if (said === null) return;
    const t = setTimeout(() => setSaid(null), SAID_MS);
    return () => clearTimeout(t);
  }, [said]);
  const { open, toggle, anchor, trigger, menuProps } = useBarMenu(onOpenChange, () => {
    setSpot(at);
    setError(null);
  });
  const close = () => {
    toggle(false);
    trigger.current?.focus({ preventScroll: true });
  };

  const change = (next: (old: Moment[]) => Moment[]) => {
    queryClient.setQueryData<Moment[]>(key, (old) => next(old ?? []));
    void queryClient.invalidateQueries({ queryKey: MOMENTS_KEY });
  };
  const add = useMutation({
    mutationFn: async (m: { at_ms: number; note: string }) => {
      const params = { path: { id } };
      if (libraryId == null) {
        const entry = await unwrap(api.POST("/api/v1/stream/{id}/save", { params }));
        queryClient.setQueryData<StreamInfo>(
          streamKey(id),
          (old) => old && { ...old, library_id: entry.id },
        );
        void queryClient.invalidateQueries({ queryKey: NZB_LIBRARY_KEY });
      }
      return unwrap(api.POST("/api/v1/stream/{id}/moments", { params, body: m }));
    },
    onSuccess: async (m) => {
      // A read under way (the release was just saved) may not know it yet.
      await queryClient.cancelQueries({ queryKey: key });
      change((old) => byTime([...old.filter((o) => o.id !== m.id), m]));
      setNote("");
      setSaid(`Moment saved at ${clock(m.at_ms / 1000)}`);
      close();
    },
    onError: setError,
  });
  /** Says what went wrong here and to the row that asked. */
  const tried = async (work: Promise<unknown>, done: () => void) => {
    setError(null);
    try {
      await work;
      done();
      // The control that was pressed is gone.
      menuProps.ref.current?.focus({ preventScroll: true });
    } catch (e) {
      setError(e);
      throw e;
    }
  };
  const move = (by: number) =>
    setSpot((old) => Math.max(0, duration > 0 ? Math.min(duration, old + by) : old + by));

  return (
    <>
      <div ref={anchor} hidden />
      <MomentPins moments={moments} duration={duration} onSeek={onSeek} />
      <BarButton
        slot="moments"
        trigger={trigger}
        label="Moments"
        tip="Save this moment"
        popup="dialog"
        open={open}
        controls={menu}
        onClick={() => toggle(!open)}
      >
        <BarIcon>
          <path d="M12 21s-6.5-5.6-6.5-11a6.5 6.5 0 0 1 13 0c0 5.4-6.5 11-6.5 11z" />
          <path d="M12 7.5v5M9.5 10h5" />
        </BarIcon>
      </BarButton>
      {open && (
        <div {...menuProps} id={menu} role="dialog" aria-label="Moments" data-moments="">
          <BarHead title="Save this moment" />
          <form
            className={s.momentForm}
            onSubmit={(e) => {
              e.preventDefault();
              if (add.isPending) return;
              setError(null);
              add.mutate({ at_ms: Math.round(spot * 1000), note: note.trim() });
            }}
          >
            <NoteField label="Note" value={note} first={typesAtOnce()} onChange={setNote} />
            <div className={s.momentSpot}>
              <button
                type="button"
                className={s.momentBtn}
                aria-label="5 seconds earlier"
                onClick={() => move(-NUDGE_S)}
              >
                −5 s
              </button>
              <output aria-label="Time">{clock(spot)}</output>
              <button
                type="button"
                className={s.momentBtn}
                aria-label="5 seconds later"
                onClick={() => move(NUDGE_S)}
              >
                +5 s
              </button>
            </div>
            <button
              type="submit"
              className={s.momentBtn}
              data-primary=""
              aria-disabled={add.isPending}
            >
              {add.isPending ? "Saving…" : "Save"}
            </button>
          </form>
          {libraryId == null && (
            <p className={s.barNote}>This also saves the release to your NZB library.</p>
          )}
          {(error ?? saved.error) != null && (
            <p role="alert" className={s.barNote}>
              {errorMessage(error ?? saved.error)}
            </p>
          )}
          {moments.length > 0 && (
            <ul className={s.barGroup} aria-label="Moments in this video">
              {moments.map((m) => (
                <Row
                  key={m.id}
                  moment={m}
                  onGo={() => {
                    close();
                    onSeek(m.at_ms / 1000);
                  }}
                  onNote={(text) =>
                    tried(saveNote(m.id, text), () =>
                      change((old) => old.map((o) => (o.id === m.id ? { ...o, note: text } : o))),
                    )
                  }
                  onDelete={() =>
                    tried(deleteMoment(m.id), () =>
                      change((old) => old.filter((o) => o.id !== m.id)),
                    )
                  }
                />
              ))}
            </ul>
          )}
        </div>
      )}
      {said && (
        <p role="status" className={s.shaderNote}>
          {said}
        </p>
      )}
    </>
  );
}
