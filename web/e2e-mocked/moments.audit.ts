// Moments in the player's own controls (docs/specs/moments.md) in real Chromium, under the server's
// Content-Security-Policy: the pins on the skin's seek bar, the note over the pointer, a press on a
// pin, the box that saves and lists them, and the way there from the list. As in chapters.audit.ts
// the playlists are real and their segments never answer.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DIST, mount } from "./harness";
import { fake } from "./synth";

const CSP = /const CSP: &str = "([^"]+)";/.exec(
  readFileSync(join(process.cwd(), "..", "src", "http", "mod.rs"), "utf8"),
)?.[1];

const READY = {
  release_name: "Moment.Test.2020.1080p",
  resume_key: "moment-test",
  copy_key: "moment-test",
  duration_ms: 600_000,
  segments: 100,
  video_codec: "vp09.00.10.08",
  width: 1280,
  height: 720,
  video_range: "SDR",
  audio: [],
  subtitles: [],
  image_subtitles: [],
  chapters: [
    { start_ms: 0, end_ms: 240_000, title: "Part one", skip: null },
    { start_ms: 240_000, end_ms: 600_000, title: "Part two", skip: null },
  ],
  health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
  video_converted: false,
  previews: false,
  missing_articles: 0,
  unavailable_articles: 0,
  gap_bytes: 0,
  silent_audio_frames: 0,
};
const LONG = "A note long enough to need more than one line over the pointer, <i>as text</i>";
const SAVED = [
  { id: 1, at_ms: 150_000, note: LONG },
  { id: 2, at_ms: 400_000, note: "" },
  { id: 3, at_ms: 598_000, note: "The very end" },
];
const MASTER = `#EXTM3U
#EXT-X-VERSION:7
#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS="vp09.00.10.08",RESOLUTION=1280x720
video.m3u8
`;
const MEDIA = `#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:6
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-MAP:URI="init.mp4"
${Array.from({ length: 100 }, (_, n) => `#EXTINF:6.0,\n${n}.m4s`).join("\n")}
#EXT-X-ENDLIST
`;

async function open(page: Page, path = "/watch/abc") {
  const stream = { ...fake("GET", "/stream/abc"), id: "abc", phase: "ready", library_id: 7 };
  const m = await mount(page, {
    "GET /stream/{id}": { ...stream, ready: READY },
    "POST /nzb-library/{id}/stream": { ...stream, ready: READY },
    "GET /positions/{key}": { __status: 404 },
    "GET /stream/{id}/moments": SAVED,
    "POST /stream/{id}/moments": { id: 9, at_ms: 395_000, note: "New one" },
    "GET /moments/{id}": {
      library_id: 7,
      at_ms: 400_000,
      resume_key: "moment-test",
      only_video: true,
    },
  });
  await page.route(/^http:\/\/app\.test\/(?!api\/|assets\/)[^.]*$/, (route) =>
    route.fulfill({
      body: readFileSync(join(DIST, "index.html")),
      contentType: "text/html",
      headers: { "content-security-policy": CSP ?? "" },
    }),
  );
  await page.route(
    /\/api\/v1\/stream\/abc\/(master\.m3u8|video\.m3u8|init\.mp4|seg|.*\.m4s)/,
    (route) => {
      const url = route.request().url();
      const playlist = { contentType: "application/vnd.apple.mpegurl" };
      if (url.includes("master.m3u8")) return route.fulfill({ ...playlist, body: MASTER });
      if (url.includes("video.m3u8")) return route.fulfill({ ...playlist, body: MEDIA });
    },
  );
  await page.goto(path);
  await expect(page.getByRole("button", { name: "Moments", exact: true })).toBeAttached({
    timeout: 60_000,
  });
  await page.evaluate(() => {
    const video = document.querySelector("video")!;
    let at = 0;
    Object.defineProperty(video, "duration", { get: () => 600, configurable: true });
    Object.defineProperty(video, "readyState", { get: () => 1, configurable: true });
    Object.defineProperty(video, "currentTime", {
      get: () => at,
      set: (to: number) => {
        at = to;
        video.dispatchEvent(new Event("seeking"));
        setTimeout(() => {
          video.dispatchEvent(new Event("seeked"));
          video.dispatchEvent(new Event("timeupdate"));
        }, 50);
      },
      configurable: true,
    });
    video.dispatchEvent(new Event("durationchange"));
  });
  return m;
}

const now = (page: Page) => page.evaluate(() => document.querySelector("video")!.currentTime);

for (const [size, vp] of [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 844 }],
  ["small phone", { width: 320, height: 844 }],
] as const) {
  test(`moments ${size}: pins on the seek bar, saved and listed from the control bar`, async ({
    page,
  }) => {
    await page.setViewportSize(vp);
    const m = await open(page);
    const pins = page.locator(".media-time-slider [data-near]");
    await expect(pins).toHaveCount(3);
    const slider = page.locator(".media-time-slider");
    const button = page.getByRole("button", { name: "Moments", exact: true });
    const wake = async () => {
      const b = (await button.boundingBox())!;
      await page.mouse.move(b.x + 2, b.y + 2);
      await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    };
    await wake();

    // Each pin's middle stands at its share of the bar, its point just above it, all in the player.
    const placed = await page.evaluate(() => {
      const bar = document.querySelector(".media-time-slider")!.getBoundingClientRect();
      const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
      const seek = document.querySelector(".video-time-slider-group")!.getBoundingClientRect();
      return {
        seekWidth: seek.width,
        barWidth: bar.width,
        pins: [...document.querySelectorAll<HTMLElement>(".media-time-slider [data-near]")].map(
          (p) => {
            const r = p.getBoundingClientRect();
            return {
              off: Math.abs(
                (r.left + r.right) / 2 - bar.left - (bar.width * parseFloat(p.style.left)) / 100,
              ),
              above: r.bottom <= bar.top + bar.height / 2 + 1,
              inside: r.left >= v.left && r.right <= v.right && r.top >= v.top,
              drawn: r.width > 8,
            };
          },
        ),
      };
    });
    console.log(size, JSON.stringify(placed));
    for (const p of placed.pins) {
      expect(p.off).toBeLessThan(1.5);
      expect(p).toMatchObject({ above: true, inside: true, drawn: true });
    }
    expect(placed.barWidth).toBeGreaterThan({ desktop: 300, phone: 100, "small phone": 60 }[size]);
    const bar = await page.evaluate(() => {
      const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
      return [...document.querySelectorAll(".video-controls button")]
        .filter((b) => b.getBoundingClientRect().width > 0)
        .every((b) => {
          const r = b.getBoundingClientRect();
          return r.left >= v.left && r.right <= v.right;
        });
    });
    expect(bar, "every control inside the player").toBe(true);

    // The note over the pointer, above the chapter and the time, as text.
    const b = (await slider.boundingBox())!;
    const y = b.y + b.height / 2;
    await expect(async () => {
      await page.mouse.move(b.x + b.width * 0.25 - 3, y);
      await page.mouse.move(b.x + b.width * 0.25 + 2, y);
      await expect(page.getByText(LONG)).toBeVisible({ timeout: 1000 });
    }).toPass({ timeout: 30_000 });
    await expect(page.locator(".media-time-slider-chapter-title")).toHaveText("Part one");
    await page.screenshot({ path: `/shots/moments-hover-${size}.png`, animations: "disabled" });
    console.log("bar", JSON.stringify([b, await slider.boundingBox()]));
    // A press beside the pin goes to the moment itself.
    await page.mouse.down();
    await page.mouse.up();
    await expect.poll(() => now(page)).toBe(150);
    // A drag from the pin still drags.
    await page.mouse.down();
    await page.mouse.move(b.x + b.width * 0.4, y, { steps: 4 });
    await page.mouse.move(b.x + b.width * 0.5, y, { steps: 4 });
    await page.mouse.up();
    await expect.poll(async () => Math.abs((await now(page)) - 300)).toBeLessThan(12);

    // The box: inside the player or a sheet on the screen; keys typed there are not the player's.
    await expect(async () => {
      await wake();
      await button.click({ timeout: 2000 });
    }).toPass({ timeout: 30_000 });
    const box = page.getByRole("dialog", { name: "Moments" });
    await expect(box).toBeVisible();
    await expect(box.getByRole("listitem")).toHaveCount(3);
    const note = box.getByLabel("Note", { exact: true });
    await expect(note).toBeFocused();
    const before = await now(page);
    await page.keyboard.type("k m f 5 note");
    await expect(note).toHaveValue("k m f 5 note");
    expect(await now(page)).toBe(before);
    expect(await page.evaluate(() => document.fullscreenElement)).toBeNull();
    const fits = await box.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return {
        onScreen: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
        sideways: el.scrollWidth > el.clientWidth,
        markup: el.querySelector("i") !== null,
        scrollY,
      };
    });
    expect(fits).toEqual({ onScreen: true, sideways: false, markup: false, scrollY: 0 });
    await page.screenshot({ path: `/shots/moments-box-${size}.png`, animations: "disabled" });
    await box.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page.getByText("Moment saved at 6:35")).toBeVisible();
    await expect(box).toHaveCount(0);
    await expect(pins).toHaveCount(4);

    // From the list: Escape closes, a press goes there.
    await expect(async () => {
      await wake();
      await button.click({ timeout: 2000 });
    }).toPass({ timeout: 30_000 });
    await page.keyboard.press("Escape");
    await expect(box).toHaveCount(0);
    await expect(async () => {
      await wake();
      await button.click({ timeout: 2000 });
    }).toPass({ timeout: 30_000 });
    await box.getByRole("button", { name: /^9:58/ }).click();
    await expect.poll(() => now(page)).toBe(598);
    expect(m.problems.filter((p) => /Refused|Content Security Policy|pageerror/.test(p))).toEqual(
      [],
    );
  });
}

test("a moment opened from the list starts there without asking", async ({ page }) => {
  await open(page, "/watch/library/7?from=moments&moment=2");
  await expect(page.getByText("Continue where you stopped?")).toHaveCount(0);
  await expect(page).toHaveURL(/\/watch\/library\/7\?from=moments$/);
  await expect(page.getByRole("link", { name: "Stop and go back" })).toHaveAttribute(
    "href",
    "/moments",
  );
});

test("the list of moments", async ({ page }) => {
  for (const [size, vp] of [
    ["desktop", { width: 1280, height: 800 }],
    ["phone", { width: 390, height: 844 }],
  ] as const) {
    await page.setViewportSize(vp);
    await mount(page, {
      "GET /moments": SAVED.map((x, i) => ({
        ...x,
        created_at: 1_760_000_000,
        library_id: 7,
        name: "Some.Film.With.A.Long.Release.Name.2020.German.DL.1080p.BluRay.x264-GROUP",
        video: i === 1 ? "Season 1/Some.Show.S01E02.1080p.mkv" : null,
        poster_version: null,
      })),
    });
    await page.goto("/moments");
    await expect(page.getByRole("list", { name: "Moments" }).getByRole("listitem")).toHaveCount(3);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
      true,
    );
    const search = (await page.getByLabel("Search your moments").boundingBox())!;
    const list = (await page.getByRole("list", { name: "Moments" }).boundingBox())!;
    expect(list.y - search.y - search.height).toBeLessThan(40);
    await page.screenshot({ path: `/shots/moments-list-${size}.png` });
  }
});
