/**
 * Drag and drop of the page (docs/specs/nzb-library.md): the browser's own, so it needs no library.
 * What is dragged is kept here, because a page cannot read a drag's data until the drop, and a target
 * has to say during the drag whether it takes it.
 */
import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type ReactNode,
} from "react";
import { fits, type Dragged, type NzbFolder } from "./model";
import s from "./NzbLibrary.module.css";

interface Drag {
  dragged: Dragged | null;
  start: (d: Dragged | null) => void;
  folders: NzbFolder[];
  onDrop: (d: Dragged, target: number | null) => void;
}

const Context = createContext<Drag | null>(null);

/** A type no other page or application reads. */
const MIME = "application/x-predatarr-nzb-move";

/** How long a drag rests on a closed folder of the list before it opens. */
export const LINGER_MS = 600;

export function DragProvider({
  folders,
  onDrop,
  children,
}: {
  folders: NzbFolder[];
  onDrop: (d: Dragged, target: number | null) => void;
  children: ReactNode;
}) {
  const [dragged, start] = useState<Dragged | null>(null);
  const value = useMemo(() => ({ dragged, start, folders, onDrop }), [dragged, folders, onDrop]);
  return <Context.Provider value={value}>{children}</Context.Provider>;
}

function useDrag(): Drag {
  const drag = useContext(Context);
  if (!drag) throw new Error("outside DragProvider");
  return drag;
}

export const useDragged = () => useDrag().dragged;

/**
 * Whether `target` (a folder, or the top with `null`) takes everything that is dragged. What sits there
 * already may come along, as long as something moves.
 */
export function takes(folders: NzbFolder[], dragged: Dragged, target: number | null): boolean {
  if (target === null && dragged.entries.length > 0) return false;
  const moving = dragged.folders.filter((f) => f.parent !== target);
  return (
    moving.every((f) => fits(folders, f.id, target)) &&
    (moving.length > 0 || dragged.entries.some((e) => e.folder !== target))
  );
}

/** The label that hangs on the pointer: a whole row would hide the folders it is carried to. */
function hangLabel(e: DragEvent, label: string) {
  const badge = document.createElement("div");
  badge.className = s.dragBadge ?? "";
  badge.textContent = label;
  document.body.append(badge);
  e.dataTransfer.setDragImage(badge, -12, -8);
  // The browser has taken its picture once this event is over.
  setTimeout(() => badge.remove(), 0);
}

/** Props making an element draggable. `pickUp` says what comes along; `null`: it stays where it is. */
export function useDragSource(pickUp: (() => { what: Dragged; label: string }) | null) {
  const { start } = useDrag();
  if (!pickUp) return {};
  return {
    draggable: true,
    onDragStart: (e: DragEvent) => {
      // A folder inside a folder's row: the innermost one is what the pointer picked up.
      e.stopPropagation();
      const { what, label } = pickUp();
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData(MIME, "move");
      hangLabel(e, label);
      start(what);
    },
    onDragEnd: () => start(null),
  };
}

/**
 * Props making an element a drop target, and whether something droppable hovers over it. `linger` runs
 * when any drag rests on it for a moment.
 */
export function useDropTarget(target: number | null, linger?: () => void) {
  const { dragged, start, folders, onDrop } = useDrag();
  // Which drag hovers here: one cancelled over this target leaves no mark on the next.
  const [hovered, setHovered] = useState<Dragged | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const settle = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  useEffect(() => settle, []);
  const open = dragged !== null && takes(folders, dragged, target);
  return {
    over: open && hovered === dragged,
    props: {
      onDragOver: (e: DragEvent) => {
        if (dragged && linger && !timer.current) timer.current = setTimeout(linger, LINGER_MS);
        // Without this the browser refuses the drop and shows so.
        if (!open) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "move";
        setHovered(dragged);
      },
      onDragLeave: (e: DragEvent) => {
        if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
        settle();
        setHovered(null);
      },
      onDrop: (e: DragEvent) => {
        settle();
        setHovered(null);
        if (!open) return;
        e.preventDefault();
        e.stopPropagation();
        start(null);
        onDrop(dragged, target);
      },
    },
  };
}
