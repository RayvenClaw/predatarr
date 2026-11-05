/** The files of a release as the stream page lists them (docs/specs/streaming.md §22). */
import { baseUrl, type Schemas } from "../../api/client";
import { formatBytes } from "../../lib/format";

export type Entry = Schemas["StreamEntry"];
export type EpubBlock = Schemas["EpubBlock"];

export const filesKey = (id: string) => ["stream-files", id] as const;

/** What the page does with a file. `video`, `image` and `epub` open; anything else is listed only. */
export type Kind = "video" | "image" | "epub" | "other";

export const kindOf = (e: Entry): Kind =>
  e.kind === "video" || e.kind === "image" || e.kind === "epub" ? e.kind : "other";

export interface Folder {
  /** The folder's own name; "" for the root. */
  name: string;
  /** Its path from the root, `/` between names. */
  path: string;
  folders: Folder[];
  files: Entry[];
  /** Files in it and below. */
  count: number;
}

export const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/** Entries grouped by the folders their paths name. Folders sort before files, both by name. */
export function tree(entries: Entry[]): Folder {
  const root: Folder = { name: "", path: "", folders: [], files: [], count: 0 };
  const byPath = new Map<string, Folder>([["", root]]);
  const folderOf = (path: string): Folder => {
    const known = byPath.get(path);
    if (known) return known;
    const cut = path.lastIndexOf("/");
    // A path is cut at its last slash, so the parent is shorter and the recursion ends at the root.
    const parent = folderOf(cut < 0 ? "" : path.slice(0, cut));
    const made: Folder = { name: path.slice(cut + 1), path, folders: [], files: [], count: 0 };
    parent.folders.push(made);
    byPath.set(path, made);
    return made;
  };
  for (const e of entries) {
    const cut = e.name.lastIndexOf("/");
    const dir =
      cut < 0
        ? ""
        : e.name
            .slice(0, cut)
            .replace(/\/{2,}/g, "/")
            .replace(/\/$/, "");
    folderOf(dir).files.push(e);
  }
  const order = (f: Folder): number => {
    f.folders.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
    f.files.sort((a, b) =>
      baseName(a.name).localeCompare(baseName(b.name), undefined, { sensitivity: "base" }),
    );
    f.count = f.folders.reduce((n, sub) => n + order(sub), f.files.length);
    return f.count;
  };
  order(root);
  return root;
}

/** A size; the encoded size of files nobody looked into is only roughly the file's. */
export const sizeText = (e: Entry) => `${e.size_exact ? "" : "about "}${formatBytes(e.size)}`;

/** How the file is stored, when that is more than "a file". */
export function packingNote(e: Entry): string | null {
  const how =
    e.packing === "rar"
      ? "in a RAR archive"
      : e.packing === "7z"
        ? "in a 7z archive"
        : e.packing === "zip"
          ? "in a ZIP archive"
          : e.packing === "split"
            ? `split into ${e.parts} pieces`
            : null;
  return [how, e.encrypted ? "encrypted" : null].filter(Boolean).join(", ") || null;
}

export const fileUrl = (id: string, n: number, tail: string) =>
  `${baseUrl()}/api/v1/stream/${encodeURIComponent(id)}/files/${n}/${tail}`;
