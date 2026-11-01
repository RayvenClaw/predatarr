/** The folder tree, the path to a folder, and a folder's tiles (docs/specs/nzb-library.md). */
import { ChevronDown, ChevronRight } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { cx } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { useDragged, useDragSource, useDropTarget } from "./dnd";
import { FolderIcon } from "./FolderIcon";
import { childrenOf, MAX_DEPTH, pathTo, type NzbFolder } from "./model";
import s from "./NzbLibrary.module.css";

/** What the tree and the tiles share: a link to a folder that keeps the rest of the address. */
export type Go = (id: number) => { to: string; onClick: () => void };

function dragOf(folder: NzbFolder) {
  return folder.is_default ? null : ({ kind: "folder", id: folder.id } as const);
}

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
  current: number;
  go: Go;
}) {
  const [open, setOpen] = useState(true);
  const inside = childrenOf(folders, folder.id);
  const source = useDragSource(dragOf(folder));
  const target = useDropTarget(folder.id);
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
  if (dragged?.kind !== "folder") return null;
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
  current: number;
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
        {dragged?.kind === "folder"
          ? `Drop it on a folder. Folders go ${MAX_DEPTH} levels deep at most.`
          : "Drag NZBs and folders onto a folder to move them."}
      </p>
    </>
  );
}

function Crumb({ folder, go, last }: { folder: NzbFolder; go: Go; last: boolean }) {
  const target = useDropTarget(folder.id);
  return (
    <li className={cx(s.crumb, target.over && s.dropping)} {...target.props}>
      {last ? (
        <span aria-current="page">{folder.name}</span>
      ) : (
        <Link draggable={false} {...go(folder.id)}>
          {folder.name}
        </Link>
      )}
    </li>
  );
}

/** Where the folder sits. Each step up is a drop target too. */
export function FolderPath({
  folders,
  current,
  go,
}: {
  folders: NzbFolder[];
  current: number;
  go: Go;
}) {
  const path = pathTo(folders, current);
  return (
    <nav aria-label="Folder path">
      <ol className={s.path}>
        {path.map((f, i) => (
          <Crumb key={f.id} folder={f} go={go} last={i === path.length - 1} />
        ))}
      </ol>
    </nav>
  );
}

function Tile({ folder, count, go }: { folder: NzbFolder; count: number; go: Go }) {
  const source = useDragSource(dragOf(folder));
  const target = useDropTarget(folder.id);
  return (
    <li className={cx(s.tile, target.over && s.dropping)} {...source} {...target.props}>
      <Link draggable={false} className={s.tileLink} {...go(folder.id)}>
        <FolderIcon folder={folder} size={28} />
        <span className={s.tileName}>{folder.name}</span>
        <span className={s.nodeCount}>{formatCount(count)}</span>
      </Link>
    </li>
  );
}

/** The folders inside the one shown. */
export function FolderTiles({
  folders,
  counts,
  go,
}: {
  folders: NzbFolder[];
  counts: Map<number, number>;
  go: Go;
}) {
  if (folders.length === 0) return null;
  return (
    <ul className={s.tiles} aria-label="Folders inside">
      {folders.map((f) => (
        <Tile key={f.id} folder={f} count={counts.get(f.id) ?? 0} go={go} />
      ))}
    </ul>
  );
}
