/**
 * Drag and drop of the page (docs/specs/nzb-library.md): the browser's own, so it needs no library
 * and a dragged row looks like the row. What is dragged is kept here, because a page cannot read a
 * drag's data until the drop, and a target has to say during the drag whether it takes it.
 */
import {
  createContext,
  useContext,
  useMemo,
  useState,
  type DragEvent,
  type ReactNode,
} from "react";
import { fits, type NzbFolder } from "./model";

export type Dragged =
  | { kind: "entry"; id: number; folder: number }
  | { kind: "folder"; id: number };

interface Drag {
  dragged: Dragged | null;
  start: (d: Dragged | null) => void;
  folders: NzbFolder[];
  onDrop: (d: Dragged, target: number | null) => void;
}

const Context = createContext<Drag | null>(null);

/** A type no other page or application reads. */
const MIME = "application/x-predatarr-nzb-move";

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

/** Whether `target` (a folder, or the top with `null`) takes what is being dragged. */
export function takes(folders: NzbFolder[], dragged: Dragged, target: number | null): boolean {
  if (dragged.kind === "entry") return target !== null && target !== dragged.folder;
  return fits(folders, dragged.id, target);
}

/** Props making an element draggable. `null`: it stays where it is. */
export function useDragSource(item: Dragged | null) {
  const { start } = useDrag();
  if (!item) return {};
  return {
    draggable: true,
    onDragStart: (e: DragEvent) => {
      // A folder inside a folder's row: the innermost one is what the pointer picked up.
      e.stopPropagation();
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData(MIME, String(item.id));
      start(item);
    },
    onDragEnd: () => start(null),
  };
}

/** Props making an element a drop target, and whether something droppable hovers over it. */
export function useDropTarget(target: number | null) {
  const { dragged, start, folders, onDrop } = useDrag();
  // Which drag hovers here: one cancelled over this target leaves no mark on the next.
  const [hovered, setHovered] = useState<Dragged | null>(null);
  const open = dragged !== null && takes(folders, dragged, target);
  return {
    over: open && hovered === dragged,
    props: {
      onDragOver: (e: DragEvent) => {
        // Without this the browser refuses the drop and shows so.
        if (!open) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "move";
        setHovered(dragged);
      },
      onDragLeave: (e: DragEvent) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setHovered(null);
      },
      onDrop: (e: DragEvent) => {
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
