import { useId, useState, type FormEvent } from "react";
import { Button, ErrorText, Field, Modal, ui } from "../../components/ui";
import { plural } from "../../lib/format";
import { endOfDay, REASON_MAX, tomorrow, type IgnoreOptions } from "./actions";
import s from "./Findings.module.css";
import type { App } from "../../lib/apps";

/** Ask for an optional reason and end date, then call `onConfirm`. */
export function IgnoreDialog({
  count,
  series,
  open,
  onOpenChange,
  onConfirm,
  busy,
  error,
}: {
  count: number;
  /** Ignoring a whole series, future episodes included, instead of `count` items. */
  series?: Pick<App, "title" | "items">;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: (options: IgnoreOptions) => void;
  busy: boolean;
  error: unknown;
}) {
  const id = useId();
  const [reason, setReason] = useState("");
  const [forever, setForever] = useState(true);
  const [date, setDate] = useState(tomorrow());
  const min = tomorrow();
  const until = forever ? undefined : endOfDay(date);
  const dateError =
    !forever && (until === null || until === undefined || date < min)
      ? "Pick a date after today."
      : undefined;
  const reasonError = reason.length > REASON_MAX ? `At most ${REASON_MAX} characters.` : undefined;

  function submit(e: FormEvent) {
    e.preventDefault();
    if (dateError || reasonError) return;
    onConfirm({ reason: reason.trim() || undefined, until: until ?? undefined });
  }

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title={series ? `Ignore this ${series.title}` : `Ignore ${plural(count, "item")}`}
      description={
        series
          ? `Its ${series.items}, and the ones added later, stay visible under the Ignored status and are not hunted while ignored.`
          : "Ignored items stay visible under the Ignored status and are not hunted while ignored."
      }
      dirty={reason !== "" || !forever}
      busy={busy}
      footer={
        <>
          <Button disabled={busy} onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button type="submit" form={`${id}-form`} variant="primary" busy={busy}>
            Ignore
          </Button>
        </>
      }
    >
      <form id={`${id}-form`} className={s.dialogForm} onSubmit={submit} noValidate>
        {/* One line: the server takes no line breaks, and Enter then submits as elsewhere. */}
        <Field
          label="Reason (optional)"
          hint={`${reason.length} / ${REASON_MAX} characters`}
          error={reasonError}
        >
          {(p) => (
            <input
              {...p}
              className={ui.input}
              type="text"
              maxLength={REASON_MAX}
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
          )}
        </Field>
        <fieldset className={s.untilSet}>
          <legend className={ui.label}>How long</legend>
          <label className={ui.check}>
            <input
              type="radio"
              name={`${id}-until`}
              checked={forever}
              onChange={() => setForever(true)}
            />
            Forever
          </label>
          <label className={ui.check}>
            <input
              type="radio"
              name={`${id}-until`}
              checked={!forever}
              onChange={() => setForever(false)}
            />
            Until a date
          </label>
          {!forever && (
            <Field label="Last day" hint="Ignored through the end of this day." error={dateError}>
              {(p) => (
                <input
                  {...p}
                  className={ui.input}
                  type="date"
                  min={min}
                  value={date}
                  onChange={(e) => setDate(e.target.value)}
                />
              )}
            </Field>
          )}
        </fieldset>
        <ErrorText error={error} />
      </form>
    </Modal>
  );
}
