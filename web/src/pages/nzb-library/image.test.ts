import { afterEach, describe, expect, it, vi } from "vitest";
import { drawn, encoded, posterFrom } from "./image";

/** A canvas that records what it was asked for and answers like a browser that writes `writes`. */
function fakeCanvas(writes: string[]) {
  const asked: string[] = [];
  const context = { drawImage: vi.fn(), imageSmoothingQuality: "low" };
  const canvas = {
    width: 0,
    height: 0,
    getContext: () => context,
    toBlob: (done: (b: Blob | null) => void, type: string) => {
      asked.push(type);
      done(new Blob(["x"], { type: writes.includes(type) ? type : "image/png" }));
    },
  };
  return { canvas: canvas as unknown as HTMLCanvasElement, asked, context };
}

afterEach(() => vi.unstubAllGlobals());
afterEach(() => vi.restoreAllMocks());

describe("drawing a picture", () => {
  it("scales the longest side down, and never up", () => {
    const { canvas, context } = fakeCanvas([]);
    vi.spyOn(document, "createElement").mockReturnValue(canvas);
    const source = {} as CanvasImageSource;
    expect(drawn(source, 1920, 1080, 720)).toBe(canvas);
    expect([canvas.width, canvas.height]).toEqual([720, 405]);
    expect(context.drawImage).toHaveBeenCalledWith(source, 0, 0, 720, 405);
    drawn(source, 1000, 1500, 720);
    expect([canvas.width, canvas.height]).toEqual([480, 720]);
    drawn(source, 300, 200, 720);
    expect([canvas.width, canvas.height]).toEqual([300, 200]);
  });
});

describe("encoding a picture", () => {
  it("writes WebP where the browser can", async () => {
    const { canvas, asked } = fakeCanvas(["image/webp"]);
    expect((await encoded(canvas)).type).toBe("image/webp");
    expect(asked).toEqual(["image/webp"]);
  });

  it("falls back to JPEG rather than the large PNG Safari answers with", async () => {
    const { canvas, asked } = fakeCanvas(["image/jpeg"]);
    expect((await encoded(canvas)).type).toBe("image/jpeg");
    expect(asked).toEqual(["image/webp", "image/jpeg"]);
  });
});

describe("a poster from a file", () => {
  it("re-encodes even a small file, so no list loads megabytes, and frees the bitmap", async () => {
    const { canvas } = fakeCanvas(["image/webp"]);
    vi.spyOn(document, "createElement").mockReturnValue(canvas);
    const close = vi.fn();
    vi.stubGlobal(
      "createImageBitmap",
      vi.fn(async () => ({ width: 2000, height: 3000, close })),
    );
    const poster = await posterFrom(new File(["x"], "a.png", { type: "image/png" }));
    expect(poster.type).toBe("image/webp");
    expect([canvas.width, canvas.height]).toEqual([480, 720]);
    expect(close).toHaveBeenCalledOnce();
  });

  it("says so when the file is no picture", async () => {
    vi.stubGlobal(
      "createImageBitmap",
      vi.fn(async () => {
        throw new Error("bad");
      }),
    );
    await expect(posterFrom(new File(["x"], "a.png"))).rejects.toThrow(/could not be read/);
  });
});
