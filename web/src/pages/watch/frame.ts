/** The picture on screen, as a poster for the NZB Library (docs/specs/nzb-library.md). */
import { ShownError } from "../../api/client";
import { encoded, posterCanvas } from "../nzb-library/image";

/** The blob goes to the server; the `data:` URL shows it, since the CSP has no `blob:` for images. */
export type Frame = { blob: Blob; url: string };

/** There is a picture to take: the film got somewhere, and the element holds a decoded frame. */
export const showsFrame = (video: HTMLVideoElement) =>
  video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA &&
  video.videoWidth > 0 &&
  video.currentTime > 0;

/** Stops the film for the question; whether it was playing. */
export function hold(video: HTMLVideoElement) {
  const playing = !video.paused;
  video.pause();
  return playing;
}

export const carryOn = (video: HTMLVideoElement) => void video.play().catch(() => {});

/** Some browsers hand back an empty picture rather than an error (Safari, for some sources). */
function isBlank(canvas: HTMLCanvasElement) {
  const data = canvas.getContext("2d")?.getImageData(0, 0, canvas.width, canvas.height).data;
  if (!data) return true;
  for (let i = 0; i < data.length; i += 4) {
    if ((data[i] ?? 0) > 8 || (data[i + 1] ?? 0) > 8 || (data[i + 2] ?? 0) > 8) return false;
  }
  return true;
}

const dataUrl = (blob: Blob) =>
  new Promise<string>((done, fail) => {
    const reader = new FileReader();
    reader.onload = () => done(String(reader.result));
    reader.onerror = () => fail(new Error("This picture could not be read."));
    reader.readAsDataURL(blob);
  });

export async function grabFrame(video: HTMLVideoElement): Promise<Frame> {
  const canvas = posterCanvas(video);
  if (isBlank(canvas))
    throw new ShownError("This frame is black, or the browser would not hand it over.");
  const blob = await encoded(canvas);
  return { blob, url: await dataUrl(blob) };
}
