/** The folder tree and the path to a folder (docs/specs/nzb-library.md). */
import { ChevronDown, ChevronRight } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { cx } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { useDragged, useDragSource, useDropTarget } from "./dnd";
import { FolderIcon } from "./FolderIcon";
import { childrenOf, draggedOf, folderItem, MAX_DEPTH, pathTo, type NzbFolder } from "./model";
import s from "./NzbLibrary.module.css";

/** What the tree, the path and the list share: a link to a folder that keeps the rest of the address. */
export type Go = (id: number | "top") => { to: string; onClick: () => void };

function Node({
  folder,
  folders,
  counts,
  current,
  go,
}: {
  folder: NzbFolder;
  folders: NzbFolder[];
  counts: Map<number, number>;
  current: number | null;
  go: Go;
}) {
  const [open, setOpen] = useState(true);
  const inside = childrenOf(folders, folder.id);
  const source = useDragSource(
    folder.is_default
      ? null
      : () => ({ what: draggedOf([folderItem(folder)]), label: folder.name }),
  );
  const target = useDropTarget(folder.id, open ? undefined : () => setOpen(true));
  const shown = folder.id === current;
  return (
    <li>
      <div
        className={cx(s.node, shown && s.nodeCurrent, target.over && s.dropping)}
        data-folder={folder.name}
        {...source}
        {...target.props}
      >
        {inside.length > 0 ? (
          <button
            type="button"
            className={s.toggle}
            aria-expanded={open}
            aria-label={`${open ? "Close" : "Open"} ${folder.name}`}
            onClick={() => setOpen(!open)}
          >
            {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          </button>
        ) : (
          <span className={s.toggle} />
        )}
        <Link
          className={s.nodeLink}
          draggable={false}
          aria-current={shown ? "true" : undefined}
          {...go(folder.id)}
        >
          <FolderIcon folder={folder} />
          <span className={s.nodeName}>{folder.name}</span>
          <span className={s.nodeCount}>{formatCount(counts.get(folder.id) ?? 0)}</span>
        </Link>
      </div>
      {open && inside.length > 0 && (
        <ul className={s.branch}>
          {inside.map((f) => (
            <Node
              key={f.id}
              folder={f}
              folders={folders}
              counts={counts}
              current={current}
              go={go}
            />
          ))}
        </ul>
      )}
    </li>
  );
}

/** Moves a folder out to the top level. It shows only while a folder is dragged. */
function TopLevel() {
  const dragged = useDragged();
  const target = useDropTarget(null);
  if (!dragged || dragged.folders.length === 0 || dragged.entries.length > 0) return null;
  return (
    <div className={cx(s.topLevel, target.over && s.dropping)} {...target.props}>
      Top level
    </div>
  );
}

export function FolderTree({
  folders,
  counts,
  current,
  go,
}: {
  folders: NzbFolder[];
  counts: Map<number, number>;
  current: number | null;
  go: Go;
}) {
  const dragged = useDragged();
  return (
    <>
      <ul className={s.tree}>
        {childrenOf(folders, null).map((f) => (
          <Node key={f.id} folder={f} folders={folders} counts={counts} current={current} go={go} />
        ))}
      </ul>
      <TopLevel />
      <p className={s.treeHint}>
        {dragged && dragged.folders.length > 0
          ? `Drop it on a folder. Folders go ${MAX_DEPTH} levels deep at most.`
          : "Drag NZBs and folders onto a folder to move them. A closed folder opens while you wait on it."}
      </p>
    </>
  );
}

function Crumb({ id, name, go, last }: { id: number | null; name: string; go: Go; last: boolean }) {
  const target = useDropTarget(id);
  return (
    <li className={cx(s.crumb, target.over && s.dropping)} {...target.props}>
      {last ? (
        <span aria-current="page">{name}</span>
      ) : (
        <Link draggable={false} {...go(id ?? "top")}>
          {name}
        </Link>
      )}
    </li>
  );
}

/** Where the folder sits, from the top level on (`null`). Each step up is a drop target too. */
export function FolderPath({
  folders,
  current,
  go,
}: {
  folders: NzbFolder[];
  current: number | null;
  go: Go;
}) {
  const path = current === null ? [] : pathTo(folders, current);
  return (
    <nav aria-label="Folder path">
      <ol className={s.path}>
        <Crumb id={null} name="Library" go={go} last={path.length === 0} />
        {path.map((f, i) => (
          <Crumb key={f.id} id={f.id} name={f.name} go={go} last={i === path.length - 1} />
        ))}
      </ol>
    </nav>
  );
}
