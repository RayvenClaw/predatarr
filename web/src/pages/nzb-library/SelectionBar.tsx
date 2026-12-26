/** The line above the list: what is picked and what can be done with it (docs/specs/nzb-library.md). */
import { X } from "lucide-react";
import { Button } from "../../components/ui";
import { formatBytes, plural } from "../../lib/format";
import { countText, draggedOf, itemsText, type Item } from "./model";
import s from "./NzbLibrary.module.css";

export function SelectionBar({
  picked,
  total,
  bytes,
  all,
  cut,
  busy,
  canPaste,
  onAll,
  onClear,
  onMove,
  onCut,
  onSuggest,
  onDelete,
  onPaste,
  onCancelCut,
}: {
  picked: Item[];
  /** Rows of the list, for its line while nothing is picked. */
  total: number;
  /** What the picked ones weigh. */
  bytes: number;
  all: boolean;
  /** What waits to be pasted. */
  cut: Item[];
  busy: boolean;
  canPaste: boolean;
  onAll: () => void;
  onClear: () => void;
  onMove: () => void;
  onCut: () => void;
  onSuggest: () => void;
  onDelete: () => void;
  onPaste: () => void;
  onCancelCut: () => void;
}) {
  const some = picked.length > 0;
  return (
    <div className={s.bar} role="group" aria-label="Selection" data-active={some || cut.length > 0}>
      <label className={s.pickBox}>
        <input
          type="checkbox"
          aria-label="Select all"
          checked={all}
          disabled={total === 0}
          ref={(el) => {
            if (el) el.indeterminate = some && !all;
          }}
          onChange={onAll}
        />
      </label>
      <span className={s.barText} aria-live="polite">
        {some ? (
          <>
            <strong>{countText(draggedOf(picked))}</strong> selected · {formatBytes(bytes)}
          </>
        ) : cut.length > 0 ? (
          `Cut: ${itemsText(cut)}. Open the folder to move to, then paste.`
        ) : (
          <>
            {plural(total, "item", "items")}
            <span className={s.barHint}>
              {" "}
              · Click to select, with Ctrl or Shift for several. Double-click to open.
            </span>
          </>
        )}
      </span>
      {some && (
        <Button
          size="sm"
          variant="ghost"
          icon
          className={s.barClear}
          aria-label="Clear selection"
          onClick={onClear}
        >
          <X size={16} aria-hidden="true" />
        </Button>
      )}
      <div className={s.barActions}>
        {cut.length > 0 && (
          <>
            <Button size="sm" variant="primary" busy={busy} disabled={!canPaste} onClick={onPaste}>
              Paste here
            </Button>
            <Button size="sm" onClick={onCancelCut}>
              Cancel cut
            </Button>
          </>
        )}
        {some && cut.length === 0 && (
          <>
            <Button size="sm" variant="primary" onClick={onMove}>
              Move…
            </Button>
            <Button size="sm" onClick={onCut}>
              Cut
            </Button>
            {picked.some((i) => i.kind === "entry") && (
              <Button size="sm" onClick={onSuggest}>
                Suggest names…
              </Button>
            )}
            <Button size="sm" variant="danger" onClick={onDelete}>
              Delete…
            </Button>
          </>
        )}
      </div>
    </div>
  );
}
