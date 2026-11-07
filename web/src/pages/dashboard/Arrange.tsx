import {
  useEffect,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import { flushSync } from "react-dom";
import { Button, buttonClass, cx, ui } from "../../components/ui";
import s from "./Dashboard.module.css";
import {
  CARD_MIN_REM,
  clamp,
  MAX_HEIGHT,
  MIN_HEIGHT,
  moveTo,
  resize,
  snapHeight,
  useDashboardLayout,
  type CardLayout,
} from "./layout";

/** How much an arrow key on the resize grip changes the height. */
const KEY_HEIGHT_STEP = 40;
/** A pointer that moved less than this up or down resized the width only. */
const HEIGHT_THRESHOLD = 4;

/** The grid's column count, from its width the way `auto-fill` tells it from `--card-min`. */
function useColumns(grid: HTMLElement | null) {
  const [columns, setColumns] = useState(1);
  useEffect(() => {
    if (!grid) return;
    const read = () => {
      const width = grid.getBoundingClientRect().width;
      if (width <= 0) return;
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
      const gap = parseFloat(getComputedStyle(grid).columnGap) || 0;
      setColumns(Math.max(1, Math.floor((width + gap) / (CARD_MIN_REM * rem + gap))));
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(grid);
    return () => ro.disconnect();
  }, [grid]);
  return columns;
}

/** A drag in progress: the card, its pointer, and the layout each move of it makes, if new. */
interface Drag {
  id: string;
  pointerId: number;
  move: (e: globalThis.PointerEvent) => CardLayout[] | undefined;
}

/**
 * The dashboard grid's arrangement: its cards in order, and while `editing` the controls that
 * move and size them. A drag shows its result as it goes and is saved when the pointer lets go.
 */
/**
 * Arranging the cards `ids`. Those in `hidden` keep their place but are not on screen, so a
 * move steps over them: otherwise "later" could put a card behind one nobody sees.
 */
export function useArrange(ids: string[], editing: boolean, hidden: readonly string[] = []) {
  const layout = useDashboardLayout(ids);
  const [grid, setGrid] = useState<HTMLDivElement | null>(null);
  const columns = useColumns(grid);
  const [draft, setDraft] = useState<CardLayout[] | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  // A drag left behind by leaving edit mode shows nothing and is saved by nothing.
  const active = editing ? drag?.id : undefined;
  const cards = (active && draft) || layout.cards;
  const { save } = layout;

  // Follows the dragging pointer until it lets go; Escape or a cancelled pointer puts the card
  // back. Leaving the page or edit mode drops the listeners with the drag unsaved.
  useEffect(() => {
    if (!drag || !editing) return;
    let last: CardLayout[] | undefined;
    const onMove = (ev: globalThis.PointerEvent) => {
      if (ev.pointerId !== drag.pointerId) return;
      const next = drag.move(ev);
      if (next && next !== last) {
        last = next;
        setDraft(next);
      }
    };
    const end = (keep: boolean) => {
      if (keep && last) save(last);
      setDraft(null);
      setDrag(null);
    };
    const onUp = (ev: globalThis.PointerEvent) => ev.pointerId === drag.pointerId && end(true);
    const onCancel = (ev: globalThis.PointerEvent) => ev.pointerId === drag.pointerId && end(false);
    const onKey = (ev: globalThis.KeyboardEvent) => ev.key === "Escape" && end(false);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKey);
    };
  }, [drag, editing, save]);

  /**
   * Saves `next`. A keyboard move re-inserts the card's node, which drops focus, so the change
   * renders at once and focus goes back to the control that made it.
   */
  function commit(next: CardLayout[], id: string, control: string) {
    flushSync(() => save(next));
    for (const el of grid?.querySelectorAll<HTMLElement>("[data-card]") ?? []) {
      if (el.dataset.card !== id) continue;
      el.querySelector<HTMLElement>(`[data-control="${control}"]`)?.focus();
    }
  }

  function track(id: string, e: PointerEvent<HTMLElement>, move: Drag["move"]) {
    if (e.button !== 0 || !grid) return;
    e.preventDefault();
    setDraft(null);
    setDrag({ id, pointerId: e.pointerId, move });
  }

  function startMove(id: string, e: PointerEvent<HTMLElement>) {
    let order = cards;
    track(id, e, (ev) => {
      const over = document
        .elementFromPoint(ev.clientX, ev.clientY)
        ?.closest<HTMLElement>("[data-card]");
      const target = over && grid?.contains(over) ? over.dataset.card : undefined;
      if (!target || target === id) return undefined;
      order = moveTo(
        order,
        id,
        order.findIndex((c) => c.id === target),
      );
      return order;
    });
  }

  function startResize(id: string, e: PointerEvent<HTMLElement>) {
    const item = e.currentTarget.closest<HTMLElement>("[data-card]");
    if (!item || !grid) return;
    const box = item.getBoundingClientRect();
    const gap = parseFloat(getComputedStyle(grid).columnGap) || 0;
    const column = (grid.getBoundingClientRect().width - gap * (columns - 1)) / columns;
    const [x, y] = [e.clientX, e.clientY];
    const current = cards.find((c) => c.id === id);
    let next = cards;
    track(id, e, (ev) => {
      const cols = clamp(
        Math.round((box.width + ev.clientX - x + gap) / (column + gap)),
        1,
        columns,
      );
      const dy = ev.clientY - y;
      const height =
        Math.abs(dy) >= HEIGHT_THRESHOLD || current?.height !== undefined
          ? snapHeight(box.height + dy)
          : undefined;
      const sized = resize(next, id, { cols, height });
      const was = next.find((c) => c.id === id);
      const now = sized.find((c) => c.id === id);
      if (was?.cols === now?.cols && was?.height === now?.height) return undefined;
      next = sized;
      return next;
    });
  }

  const shown = cards.filter((c) => !hidden.includes(c.id));
  /** Where `id` lands one shown card earlier (-1) or later (1); undefined at either end. */
  function step(id: string, by: number): number | undefined {
    const next = shown[shown.findIndex((c) => c.id === id) + by];
    return next ? cards.findIndex((c) => c.id === next.id) : undefined;
  }

  function onHandleKey(id: string, e: KeyboardEvent<HTMLElement>) {
    const by = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[e.key];
    if (!by) return;
    e.preventDefault();
    const to = step(id, by);
    if (to !== undefined) commit(moveTo(cards, id, to), id, "handle");
  }

  function onGripKey(card: CardLayout, span: number, e: KeyboardEvent<HTMLElement>) {
    const item = e.currentTarget.closest<HTMLElement>("[data-card]");
    const height = card.height ?? item?.getBoundingClientRect().height ?? MIN_HEIGHT;
    const patch = {
      ArrowLeft: { cols: span - 1 },
      ArrowRight: { cols: Math.min(span + 1, columns) },
      ArrowUp: { height: clamp(height - KEY_HEIGHT_STEP, MIN_HEIGHT, MAX_HEIGHT) },
      ArrowDown: { height: clamp(height + KEY_HEIGHT_STEP, MIN_HEIGHT, MAX_HEIGHT) },
    }[e.key];
    if (!patch) return;
    e.preventDefault();
    commit(resize(cards, card.id, patch), card.id, "grip");
  }

  /**
   * One card in the grid: `children` sized and placed as the layout says, and while editing the
   * controls to move and size it. `name` says which card they are for.
   */
  function item(card: CardLayout, name: string, children: ReactNode) {
    const span = Math.min(card.cols, columns);
    const style: CSSProperties = {};
    if (span > 1) style.gridColumn = `span ${span}`;
    if (card.height !== undefined) style.height = `${card.height}px`;
    const [earlier, later] = [step(card.id, -1), step(card.id, 1)];
    const button = (
      control: string,
      label: string,
      text: string,
      off: boolean,
      onClick: () => void,
    ) => (
      // aria-disabled, not disabled: the last move or size step keeps focus on the button.
      <Button
        variant="ghost"
        size="sm"
        icon
        data-control={control}
        aria-label={label}
        aria-disabled={off || undefined}
        onClick={() => !off && onClick()}
      >
        <span aria-hidden>{text}</span>
      </Button>
    );
    return (
      <div
        key={card.id}
        data-card={card.id}
        className={cx(
          s.item,
          card.id === "discovery" ? s.discoveryItem : s.instanceItem,
          card.height !== undefined && s.sized,
          active === card.id && s.active,
        )}
        style={style}
      >
        {editing && (
          <div className={s.toolbar} role="group" aria-label={`Arrange ${name}`}>
            <button
              type="button"
              className={cx(buttonClass("ghost", "sm"), ui.iconButton, s.handle)}
              data-control="handle"
              aria-label={`Move ${name}`}
              aria-describedby="arrange-hint"
              aria-keyshortcuts="ArrowLeft ArrowRight"
              onPointerDown={(e) => startMove(card.id, e)}
              onKeyDown={(e) => onHandleKey(card.id, e)}
            >
              <span aria-hidden>⠿</span>
            </button>
            {button("earlier", `Move ${name} earlier`, "←", earlier === undefined, () =>
              commit(moveTo(cards, card.id, earlier ?? 0), card.id, "earlier"),
            )}
            {button("later", `Move ${name} later`, "→", later === undefined, () =>
              commit(moveTo(cards, card.id, later ?? 0), card.id, "later"),
            )}
            <span className={s.toolbarGap} />
            {button("narrower", `Make ${name} narrower`, "−", span <= 1, () =>
              commit(resize(cards, card.id, { cols: span - 1 }), card.id, "narrower"),
            )}
            <span className={cx(ui.hint, s.span)}>
              {span} {span === 1 ? "column" : "columns"}
            </span>
            {button("wider", `Make ${name} wider`, "+", span >= columns, () =>
              commit(resize(cards, card.id, { cols: span + 1 }), card.id, "wider"),
            )}
            {card.height !== undefined && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() =>
                  commit(resize(cards, card.id, { height: undefined }), card.id, "grip")
                }
              >
                Fit height
              </Button>
            )}
          </div>
        )}
        {children}
        {editing && (
          <button
            type="button"
            className={s.grip}
            data-control="grip"
            aria-label={`Resize ${name}`}
            aria-describedby="arrange-hint"
            aria-keyshortcuts="ArrowLeft ArrowRight ArrowUp ArrowDown"
            onPointerDown={(e) => startResize(card.id, e)}
            onKeyDown={(e) => onGripKey(card, span, e)}
          />
        )}
      </div>
    );
  }

  return { cards, setGrid, item, customized: layout.customized, reset: layout.reset };
}

/** What the arrange controls do, which the handles and grips point to. */
export function ArrangeHint() {
  return (
    <p id="arrange-hint" className={ui.hint}>
      Drag a card by its handle <span aria-hidden>⠿</span> to move it and by its bottom-right corner
      to resize it, or use the arrow keys on either. The layout is saved in this browser.
    </p>
  );
}
