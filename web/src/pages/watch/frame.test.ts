import { afterEach, describe, expect, it, vi } from "vitest";
import { carryOn, grabFrame, hold, showsFrame } from "./frame";

const video = (over: Record<string, unknown> = {}) =>
  ({
    readyState: 4,
    videoWidth: 1920,
    videoHeight: 1080,
    currentTime: 90,
    paused: false,
    pause: vi.fn(),
    play: vi.fn(async () => {}),
    ...over,
  }) as unknown as HTMLVideoElement;

function canvasWith(rgb: number) {
  const canvas = {
    width: 0,
    height: 0,
    getContext: () => ({
      drawImage: () => {},
      getImageData: (_x: number, _y: number, w: number, h: number) => ({
        data: new Uint8ClampedArray(w * h * 4).fill(rgb),
      }),
    }),
    toBlob: (done: (b: Blob | null) => void, type: string) => done(new Blob(["frame"], { type })),
  };
  vi.spyOn(document, "createElement").mockReturnValue(canvas as unknown as HTMLCanvasElement);
}

afterEach(() => vi.restoreAllMocks());

describe("taking a frame", () => {
  it("needs a decoded picture of a film under way", () => {
    expect(showsFrame(video())).toBe(true);
    expect(showsFrame(video({ readyState: 1 }))).toBe(false);
    expect(showsFrame(video({ videoWidth: 0 }))).toBe(false);
    expect(showsFrame(video({ currentTime: 0 }))).toBe(false);
  });

  it("gives the blob for the server and a data URL the CSP lets the page show", async () => {
    canvasWith(120);
    const frame = await grabFrame(video());
    expect(frame.blob.type).toBe("image/webp");
    expect(frame.url).toMatch(/^data:image\/webp;base64,/);
  });

  it("refuses a black picture, which is what a browser gives when it holds one back", async () => {
    canvasWith(0);
    await expect(grabFrame(video())).rejects.toThrow(/black/);
  });

  it("stops the film and remembers whether it ran", () => {
    const running = video();
    expect(hold(running)).toBe(true);
    expect(running.pause).toHaveBeenCalled();
    expect(hold(video({ paused: true }))).toBe(false);
    carryOn(running);
    expect(running.play).toHaveBeenCalled();
  });
});
