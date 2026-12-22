// Chapters in the player's own controls (docs/specs/streaming.md §39) in real Chromium, under the
// server's Content-Security-Policy: the skin's seek bar is cut at the chapter boundaries and names
// the chapter under the pointer, the chapter that plays stands in the control bar and opens the
// list, and the chapters survive hls.js emptying the element's text tracks for each playlist it
// loads (here: the first one, and the one of another sound track). The playlists are real, their
// segments never answer: nothing needs a picture.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DIST, mount } from "./harness";
import { fake } from "./synth";

const CSP = /const CSP: &str = "([^"]+)";/.exec(
  readFileSync(join(process.cwd(), "..", "src", "http", "mod.rs"), "utf8"),
)?.[1];

const opus = (index: number, language: string) => ({
  index,
  codec: "opus",
  language,
  name: "",
  channels: 2,
  sample_rate: 48_000,
  default: index === 0,
  converted_from: null,
});
const LONG = "Part one: in which a chapter has a name far too long for any control bar to hold";
const READY = {
  release_name: "Chapter.Test.2020.1080p",
  resume_key: "chapter-test",
  copy_key: "chapter-test",
  duration_ms: 600_000,
  segments: 100,
  video_codec: "vp09.00.10.08",
  width: 1280,
  height: 720,
  video_range: "SDR",
  audio: [opus(0, "eng"), opus(1, "deu")],
  subtitles: [],
  image_subtitles: [],
  chapters: [
    { start_ms: 0, end_ms: 60_000, title: "Opening", skip: "intro" },
    { start_ms: 60_000, end_ms: 240_000, title: LONG, skip: null },
    { start_ms: 240_000, end_ms: 510_000, title: "Part <i>two</i>", skip: null },
    { start_ms: 510_000, end_ms: 600_000, title: "Credits", skip: "credits" },
  ],
  health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
  video_converted: false,
  previews: false,
  missing_articles: 0,
  unavailable_articles: 0,
  gap_bytes: 0,
  silent_audio_frames: 0,
};

const MASTER = `#EXTM3U
#EXT-X-VERSION:7
#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS="vp09.00.10.08,opus",RESOLUTION=1280x720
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

async function open(page: Page) {
  expect(CSP, "CSP constant in src/http/mod.rs").toBeTruthy();
  const info = fake("GET", "/stream/abc");
  const m = await mount(page, {
    "GET /stream/{id}": { ...info, id: "abc", phase: "ready", ready: READY },
    "GET /positions/{key}": { __status: 404 },
  });
  await page.route(/^http:\/\/app\.test\/(?!api\/|assets\/)[^.]*$/, (route) =>
    route.fulfill({
      body: readFileSync(join(DIST, "index.html")),
      contentType: "text/html",
      headers: { "content-security-policy": CSP ?? "" },
    }),
  );
  const masters: string[] = [];
  await page.route("http://app.test/api/v1/stream/abc/**", (route) => {
    const url = new URL(route.request().url());
    const playlist = { contentType: "application/vnd.apple.mpegurl" };
    if (url.pathname.endsWith("/master.m3u8")) {
      masters.push(url.search);
      return route.fulfill({ ...playlist, body: MASTER });
    }
    if (url.pathname.endsWith("/video.m3u8")) return route.fulfill({ ...playlist, body: MEDIA });
    // The film itself never arrives.
  });
  await page.goto("/watch/abc");
  await expect(page.getByRole("button", { name: "Chapters", exact: true })).toBeAttached({
    timeout: 60_000,
  });
  // The element says how long the film is and takes a seek before any of it arrived, as a real one
  // does once its first segment is in.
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
        setTimeout(() => video.dispatchEvent(new Event("seeked")), 50);
      },
      configurable: true,
    });
    video.dispatchEvent(new Event("durationchange"));
  });
  return { m, masters };
}

/** The chapters as the skin has them: the track's cues and the parts of its seek bar. */
const seen = (page: Page) =>
  page.evaluate(() => {
    const video = document.querySelector("video")!;
    const track = [...video.textTracks].filter((t) => t.kind === "chapters");
    const bar = document.querySelector(".media-time-slider")!.getBoundingClientRect();
    return {
      tracks: track.length,
      mode: track[0]?.mode,
      cues: [...(track[0]?.cues ?? [])].map((c) => (c as VTTCue).text),
      // Where each part of the bar starts and ends, in percent of the bar.
      parts: [...document.querySelectorAll<HTMLElement>(".media-time-slider-chapter")].map((p) => [
        Math.round(parseFloat(p.style.getPropertyValue("--media-slider-chapter-start"))),
        Math.round(parseFloat(p.style.getPropertyValue("--media-slider-chapter-end"))),
      ]),
      barWidth: Math.round(bar.width),
    };
  });

/** Moves the pointer onto a control as a viewer does, so that the skin's bar is up when pressed. */
async function press(page: Page, name: string) {
  const button = page.getByRole("button", { name, exact: true });
  await expect(async () => {
    const b = (await button.boundingBox())!;
    await page.mouse.move(b.x + b.width / 2 - 2, b.y + b.height / 2);
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await button.click({ timeout: 2000 });
  }).toPass({ timeout: 30_000 });
}

for (const [size, vp] of [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 844 }],
  ["small phone", { width: 320, height: 844 }],
] as const) {
  test(`chapters ${size}: in the seek bar, named in the control bar, listed from there`, async ({
    page,
  }) => {
    await page.setViewportSize(vp);
    const { m, masters } = await open(page);
    const titles = READY.chapters.map((c) => c.title);
    const cut = [
      [0, 10],
      [10, 40],
      [40, 85],
      [85, 100],
    ];
    await expect.poll(() => seen(page)).toMatchObject({ tracks: 1, mode: "hidden", cues: titles });
    expect((await seen(page)).parts).toEqual(cut);
    // "Skip intro" lies on no other control: on a phone it covered the Audio button.
    const skip = (await page.getByRole("button", { name: "Skip intro" }).boundingBox())!;
    const audio = (await page.getByRole("button", { name: /^Audio/ }).boundingBox())!;
    expect(audio.y + audio.height <= skip.y || skip.x + skip.width <= audio.x).toBe(true);
    // One control for the chapters, not the old button in the corner as well.
    const button = page.getByRole("button", { name: "Chapters", exact: true });
    await expect(button).toHaveCount(1);
    await expect(button).toHaveText("Opening");

    // Where it stands: in the skin's bar right after the seek bar on a wide player, level with
    // the other buttons; over the bar's start on a narrow one. Inside the player either way.
    const at = await page.evaluate(() => {
      const b = document.querySelector('button[aria-label="Chapters"]')!;
      const r = b.getBoundingClientRect();
      const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
      const gear = document
        .querySelector(".video-controls-settings-button")!
        .getBoundingClientRect();
      const seek = document.querySelector(".video-time-slider-group")!;
      return {
        afterSeek: b.closest("[data-slot]")?.previousElementSibling === seek,
        inControls: b.closest(".video-controls") !== null,
        level: Math.abs(r.top + r.height / 2 - (gear.top + gear.height / 2)) < 1,
        above: r.bottom <= gear.top,
        inside: r.left >= v.left && r.right <= v.right && r.top >= v.top && r.bottom <= v.bottom,
        height: Math.round(r.height),
        gear: Math.round(gear.height),
        seekWidth: Math.round(seek.getBoundingClientRect().width),
      };
    });
    expect(at).toMatchObject({
      afterSeek: true,
      inControls: true,
      inside: true,
      level: size === "desktop",
      above: size !== "desktop",
      height: at.gear,
    });
    // The name does not take the seek bar's room.
    expect(at.seekWidth).toBeGreaterThan({ desktop: 400, phone: 120, "small phone": 60 }[size]);

    // Pointing at the seek bar names the chapter there, as text.
    const slider = page.locator(".media-time-slider");
    const title = page.locator(".media-time-slider-chapter-title");
    await expect(async () => {
      const b = (await slider.boundingBox())!;
      await page.mouse.move(b.x + b.width * 0.6 - 2, b.y + b.height / 2);
      await page.mouse.move(b.x + b.width * 0.6, b.y + b.height / 2);
      await expect(title).toHaveText("Part <i>two</i>", { timeout: 1000 });
      await expect(title).toBeVisible({ timeout: 1000 });
    }).toPass({ timeout: 30_000 });
    await page.screenshot({ path: `/shots/chapters-seek-${size}.png`, animations: "disabled" });

    // The list: every chapter, the one that plays ticked and focused, inside the player (or a
    // sheet on the screen when the player is short), and it scrolls nothing.
    await press(page, "Chapters");
    const menu = page.getByRole("menu", { name: "Chapters" });
    await expect(menu).toBeVisible();
    await expect(menu.getByRole("menuitemradio")).toHaveCount(4);
    await expect(menu.getByRole("menuitemradio", { name: "Opening" })).toBeFocused();
    await expect(menu.getByRole("menuitemradio", { name: "Opening" })).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await page.screenshot({ path: `/shots/chapters-menu-${size}.png`, animations: "disabled" });
    const placed = await page.evaluate(() => {
      const menu = document.querySelector<HTMLElement>('[role="menu"][aria-label="Chapters"]')!;
      const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
      const r = menu.getBoundingClientRect();
      return {
        sheet: menu.dataset.sheet === "true",
        inPlayer: r.left >= v.left && r.right <= v.right && r.top >= v.top && r.bottom <= v.bottom,
        onScreen: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
        clipped: [...menu.querySelectorAll("button")].some((b) => b.scrollWidth > b.clientWidth),
        markup: menu.querySelector("i") !== null,
        scrollY,
      };
    });
    expect(placed).toEqual({
      sheet: size !== "desktop",
      inPlayer: size === "desktop",
      onScreen: true,
      clipped: false,
      markup: false,
      scrollY: 0,
    });

    // Choosing a chapter seeks to its start; the button then names it.
    await menu.getByRole("menuitemradio", { name: "Part <i>two</i>" }).click();
    await expect(menu).toHaveCount(0);
    await expect
      .poll(() => page.evaluate(() => document.querySelector("video")!.currentTime))
      .toBe(240);
    await expect(button).toHaveText("Part <i>two</i>");
    await expect(button).toBeFocused();
    // Escape closes the list and the focus is back on the button.
    await press(page, "Chapters");
    await expect(menu).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);

    // Other sound is another playlist on the same element: hls.js empties every text track for
    // it, and the chapters are there again afterwards.
    await press(page, "Audio track");
    await page.getByRole("menuitemradio").nth(1).click();
    await expect.poll(() => masters.at(-1)).toBe("?audio=1");
    await expect.poll(() => seen(page)).toMatchObject({ tracks: 1, mode: "hidden", cues: titles });
    expect((await seen(page)).parts).toEqual(cut);
    await page.screenshot({ path: `/shots/chapters-${size}.png`, animations: "disabled" });

    expect(m.problems.filter((p) => /Refused|Content Security Policy|pageerror/.test(p))).toEqual(
      [],
    );
  });
}
