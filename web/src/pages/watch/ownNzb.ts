/** Reading an NZB the person has (spec streaming.md §28). Kept apart from the dialog: it is small. */

/** What the server takes (`OWN_NZB_BYTES`). */
export const NZB_MAX_BYTES = 16 * 1024 * 1024;

export type Own = { text: string; name: string };

/** Whether a dragged or chosen file is an NZB, by its name: browsers have no type for it. */
export const isNzbName = (name: string) => name.toLowerCase().endsWith(".nzb");

/** The file's text and a name made of its own, or the reason it cannot be used. */
export async function readNzbFile(file: File): Promise<Own | string> {
  if (file.size > NZB_MAX_BYTES) return "That file is larger than 16 MiB.";
  if (file.size === 0) return "That file is empty.";
  let text: string;
  try {
    text = await file.text();
  } catch {
    return "That file could not be read.";
  }
  if (!text.includes("<nzb")) return "That file is not an NZB.";
  return { text, name: file.name.replace(/\.nzb$/i, "").slice(0, 255) };
}

/** Whether a drag carries files (the only kind a page takes). */
export const carriesFiles = (e: Pick<DragEvent, "dataTransfer">) =>
  Array.from(e.dataTransfer?.types ?? []).includes("Files");
