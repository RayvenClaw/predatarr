/** Images on their way to the server (docs/specs/nzb-library.md). */
import { api, ShownError, unwrap } from "../../api/client";

/** The server's limit on an image. */
export const IMAGE_MAX = 1024 * 1024;
export const IMAGE_TYPES = "image/png,image/jpeg,image/gif,image/webp";
/** The side a larger folder image is shrunk to: well above any size a folder is shown at. */
const SIDE = 256;
/** A poster's longest side: sharp in the dialog, and small enough for a list of 200 of them. */
const POSTER_SIDE = 720;

/** `source` on a canvas, its longest side at most `side`. */
export function drawn(source: CanvasImageSource, width: number, height: number, side: number) {
  const scale = Math.min(1, side / Math.max(width, height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(width * scale));
  canvas.height = Math.max(1, Math.round(height * scale));
  const context = canvas.getContext("2d");
  if (!context) throw new ShownError("This browser cannot draw the picture.");
  context.imageSmoothingQuality = "high";
  context.drawImage(source, 0, 0, canvas.width, canvas.height);
  return canvas;
}

const blobOf = (canvas: HTMLCanvasElement, type: string, quality: number) =>
  new Promise<Blob | null>((done) => canvas.toBlob(done, type, quality));

/** WebP, or JPEG where the browser cannot write it: Safari hands back a large PNG instead. */
export async function encoded(canvas: HTMLCanvasElement): Promise<Blob> {
  const webp = await blobOf(canvas, "image/webp", 0.82);
  if (webp?.type === "image/webp") return webp;
  const jpeg = await blobOf(canvas, "image/jpeg", 0.85);
  if (!jpeg) throw new ShownError("This picture could not be stored.");
  return jpeg;
}

async function bitmapOf(file: File, unreadable: string) {
  try {
    return await createImageBitmap(file);
  } catch {
    throw new ShownError(unreadable);
  }
}

/** A file the server takes as it is, or shrunk. A folder shows a phone photo as well as a logo. */
export async function fitted(file: File): Promise<Blob> {
  if (file.size <= IMAGE_MAX) return file;
  const bitmap = await bitmapOf(file, "This file is too large and could not be read as an image.");
  const canvas = drawn(bitmap, bitmap.width, bitmap.height, SIDE);
  bitmap.close();
  return encoded(canvas);
}

/** Every poster is made small, however small the file: a list shows up to 200 at once. */
export async function posterFrom(file: File): Promise<Blob> {
  const bitmap = await bitmapOf(file, "This file could not be read as an image.");
  const canvas = drawn(bitmap, bitmap.width, bitmap.height, POSTER_SIDE);
  bitmap.close();
  return encoded(canvas);
}

/** A picture from a frame of the video on a canvas. */
export const posterCanvas = (video: HTMLVideoElement) =>
  drawn(video, video.videoWidth, video.videoHeight, POSTER_SIDE);

export async function hex(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export const setPoster = async (id: number, image: Blob) =>
  unwrap(
    api.PUT("/api/v1/nzb-library/{id}/poster", {
      params: { path: { id } },
      body: { data: await hex(image) },
    }),
  );
