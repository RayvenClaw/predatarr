/** A folder image on its way to the server (docs/specs/nzb-library.md). */

/** The server's limit on an image. */
export const IMAGE_MAX = 1024 * 1024;
export const IMAGE_TYPES = "image/png,image/jpeg,image/gif,image/webp";
/** The side a larger image is shrunk to: well above any size a folder is shown at. */
const SIDE = 256;

/** A file the server takes as it is, or shrunk. A folder shows a phone photo as well as a logo. */
export async function fitted(file: File): Promise<Blob> {
  if (file.size <= IMAGE_MAX) return file;
  let bitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    throw new Error("This file is too large and could not be read as an image.");
  }
  const scale = Math.min(1, SIDE / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  const shrunk = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/webp", 0.85));
  if (!shrunk) throw new Error("This image could not be shrunk.");
  return shrunk;
}

export async function hex(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}
