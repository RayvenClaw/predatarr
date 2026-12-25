// Picture shaders (docs/specs/streaming.md §41) in real Chromium: every preset compiles and draws
// under the server's own Content-Security-Policy, the upscalers and filters do what they are for on
// pictures with a known answer, and on the watch page the canvas covers a playing video, keeps the
// controls reachable and draws the subtitles. WebGL2 runs on SwiftShader, the CPU rasterizer, so
// this proves correctness, not speed.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DIST, mount } from "./harness";
import { fake } from "./synth";

test.use({
  launchOptions: { args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] },
});

// The policy the server sends with the page, read from its source so the two cannot drift.
const CSP = /const CSP: &str = "([^"]+)";/.exec(
  readFileSync(join(process.cwd(), "..", "src", "http", "mod.rs"), "utf8"),
)?.[1];
const ENGINE = readdirSync(join(DIST, "assets")).find((f) => /^shaderEngine-.*\.js$/.test(f));
const PRESETS = [
  "a4k-a",
  "a4k-b",
  "a4k-c",
  "a4k-a-light",
  "a4k-lines",
  "fsr",
  "cas",
  "cas-strong",
  "deband",
  "deband-fsr",
];
const UPSCALERS = ["a4k-a", "a4k-b", "a4k-c", "a4k-a-light", "fsr"];

/** Serves every page with the server's CSP, as the real server does. */
async function withPolicy(page: Page) {
  expect(CSP, "CSP constant in src/http/mod.rs").toBeTruthy();
  await page.route(/^http:\/\/app\.test\/(?!api\/|assets\/)[^.]*$/, (route) =>
    route.fulfill({
      body: readFileSync(join(DIST, "index.html")),
      contentType: "text/html",
      headers: { "content-security-policy": CSP ?? "" },
    }),
  );
}

type Result = {
  psnr: number;
  bilinear: number;
  diff: number;
  spread: number;
  sharp: number;
  sharpBilinear: number;
  bandStep: number;
  bandInputStep: number;
  passes: number;
  ms: number;
};

test("every preset compiles, draws and does its job", async ({ page }) => {
  test.setTimeout(600_000);
  const m = await mount(page);
  await withPolicy(page);
  await page.goto("/settings/account");
  expect(ENGINE, "shaderEngine chunk in dist").toBeTruthy();
  const results = await page.evaluate(
    async ({ url, presets }) => {
      type Engine = {
        loadPreset: (id: string) => Promise<unknown[]>;
        Renderer: new (
          c: HTMLCanvasElement,
          p: unknown[],
        ) => {
          draw: (f: unknown) => void;
          dispose: () => void;
          passesRun: number;
        };
      };
      const e = (await import(url)) as Engine;
      const canvas = (w: number, h: number) => {
        const c = document.createElement("canvas");
        c.width = w;
        c.height = h;
        return c;
      };
      // Line art with flat fills, the kind of picture Anime4K is trained on: ground truth at
      // 1280x720, the film at 640x360.
      const art = canvas(1280, 720);
      const g = art.getContext("2d")!;
      g.fillStyle = "#f2d6ad";
      g.fillRect(0, 0, 1280, 720);
      const fills = ["#e8665a", "#5a8fe8", "#7bc96f", "#f0c040", "#b070d0"];
      for (let i = 0; i < 18; i++) {
        g.beginPath();
        g.arc(
          80 + ((i * 197) % 1120),
          80 + ((i * 131) % 560),
          30 + ((i * 37) % 70),
          0,
          Math.PI * 2,
        );
        g.fillStyle = fills[i % fills.length]!;
        g.fill();
        g.lineWidth = 4;
        g.strokeStyle = "#1a1a1a";
        g.stroke();
      }
      g.lineWidth = 3;
      for (let i = 0; i < 24; i++) {
        g.beginPath();
        g.moveTo((i * 53) % 1280, 0);
        g.lineTo((i * 211) % 1280, 720);
        g.stroke();
      }
      const film = canvas(640, 360);
      const fg = film.getContext("2d")!;
      fg.imageSmoothingQuality = "high";
      fg.drawImage(art, 0, 0, 640, 360);
      // A banded sky: a gradient quantized to steps of 4/255, as a starved encoder leaves it, at
      // the screen's size: bands about 120 px wide with a 4-level step between them.
      const smooth = canvas(1280, 720);
      const sg = smooth.getContext("2d")!;
      const grad = sg.createLinearGradient(0, 0, 1280, 0);
      grad.addColorStop(0, "#203050");
      grad.addColorStop(1, "#4a6a9a");
      sg.fillStyle = grad;
      sg.fillRect(0, 0, 1280, 720);
      const smoothPx = sg.getImageData(0, 0, 1280, 720);
      const banded = canvas(1280, 720);
      const bandedPx = new ImageData(new Uint8ClampedArray(smoothPx.data), 1280, 720);
      for (let i = 0; i < bandedPx.data.length; i++)
        if (i % 4 !== 3) bandedPx.data[i] = Math.round(bandedPx.data[i]! / 4) * 4;
      banded.getContext("2d")!.putImageData(bandedPx, 0, 0);

      const read = (src: CanvasImageSource, w: number, h: number) => {
        const c = canvas(w, h);
        const cg = c.getContext("2d")!;
        cg.imageSmoothingQuality = "high";
        cg.drawImage(src, 0, 0, w, h);
        return cg.getImageData(0, 0, w, h).data;
      };
      const psnr = (a: Uint8ClampedArray, b: Uint8ClampedArray) => {
        let se = 0;
        let n = 0;
        for (let i = 0; i < a.length; i++) {
          if (i % 4 === 3) continue;
          se += (a[i]! - b[i]!) ** 2;
          n++;
        }
        return 10 * Math.log10((255 * 255) / (se / n));
      };
      const meanDiff = (a: Uint8ClampedArray, b: Uint8ClampedArray) => {
        let s = 0;
        for (let i = 0; i < a.length; i++) if (i % 4 !== 3) s += Math.abs(a[i]! - b[i]!);
        return s / ((a.length / 4) * 3);
      };
      const stddev = (a: Uint8ClampedArray) => {
        let s = 0;
        let s2 = 0;
        const n = a.length / 4;
        for (let i = 0; i < a.length; i += 4) {
          s += a[i + 1]!;
          s2 += a[i + 1]! ** 2;
        }
        return Math.sqrt(s2 / n - (s / n) ** 2);
      };
      // Mean absolute Laplacian of the green channel: how much fine detail there is.
      const sharpness = (a: Uint8ClampedArray, w: number, h: number) => {
        let s = 0;
        for (let y = 1; y < h - 1; y++)
          for (let x = 1; x < w - 1; x++) {
            const i = (y * w + x) * 4 + 1;
            s += Math.abs(4 * a[i]! - a[i - 4]! - a[i + 4]! - a[i - w * 4]! - a[i + w * 4]!);
          }
        return s / ((w - 2) * (h - 2));
      };

      // The largest jump between neighbouring columns, averaged down each column so grain cancels:
      // the step a band edge shows.
      const step = (a: Uint8ClampedArray, w: number, h: number) => {
        const col = new Float64Array(w);
        for (let y = 0; y < h; y++)
          for (let x = 0; x < w; x++) col[x]! += a[(y * w + x) * 4 + 1]! / h;
        let max = 0;
        for (let x = 20; x < w - 21; x++) max = Math.max(max, Math.abs(col[x + 1]! - col[x]!));
        return max;
      };
      const truth = read(art, 1280, 720);
      const bilinear = read(film, 1280, 720);
      const out: Record<string, unknown> = {};
      for (const id of presets) {
        const t0 = performance.now();
        const passes = await e.loadPreset(id);
        const target = canvas(1280, 720);
        const r = new e.Renderer(target, passes);
        r.draw({ source: film, native: { w: 640, h: 360 }, box: { x: 0, y: 0, w: 1280, h: 720 } });
        const shaded = read(target, 1280, 720);
        const ran = r.passesRun;
        r.draw({
          source: banded,
          native: { w: 1280, h: 720 },
          box: { x: 0, y: 0, w: 1280, h: 720 },
        });
        const debanded = read(target, 1280, 720);
        r.dispose();
        out[id] = {
          psnr: psnr(shaded, truth),
          bilinear: psnr(bilinear, truth),
          diff: meanDiff(shaded, bilinear),
          spread: stddev(shaded),
          sharp: sharpness(shaded, 1280, 720),
          sharpBilinear: sharpness(bilinear, 1280, 720),
          bandStep: step(debanded, 1280, 720),
          bandInputStep: step(bandedPx.data, 1280, 720),
          passes: ran,
          ms: performance.now() - t0,
        };
      }
      return out;
    },
    { url: `/assets/${ENGINE}`, presets: PRESETS },
  );
  console.log(JSON.stringify(results, null, 1));
  for (const id of PRESETS) {
    const r = results[id] as Result;
    expect(r.passes, `${id} ran passes`).toBeGreaterThan(0);
    expect(r.spread, `${id} drew a picture`).toBeGreaterThan(20);
    expect(r.diff, `${id} changed the picture`).toBeGreaterThan(0.3);
  }
  // Upscalers come closer to the full-size drawing than the browser's own smooth scaling.
  for (const id of UPSCALERS) {
    const r = results[id] as Result;
    expect(r.psnr, `${id} PSNR against the full-size drawing`).toBeGreaterThan(r.bilinear);
  }
  for (const id of ["cas", "cas-strong", "fsr"]) {
    const r = results[id] as Result;
    expect(r.sharp, `${id} sharpens`).toBeGreaterThan(r.sharpBilinear);
  }
  const strong = results["cas-strong"] as Result;
  expect(strong.sharp).toBeGreaterThan((results.cas as Result).sharp);
  for (const id of ["deband", "deband-fsr"]) {
    const r = results[id] as Result;
    expect(r.bandStep, `${id} smooths the band edges`).toBeLessThan(r.bandInputStep / 2);
  }
  expect(m.problems.filter((p) => /Refused|Content Security Policy|pageerror/.test(p))).toEqual([]);
});

const READY = {
  release_name: "Shader.Test.2020.1080p",
  resume_key: "shader-test",
  copy_key: "shader-test",
  duration_ms: 600_000,
  segments: 100,
  video_codec: "vp09.00.10.08",
  width: 1280,
  height: 720,
  video_range: "SDR",
  audio: [],
  subtitles: [],
  image_subtitles: [],
  chapters: [],
  health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
  video_converted: false,
  previews: false,
  missing_articles: 0,
  unavailable_articles: 0,
  gap_bytes: 0,
  silent_audio_frames: 0,
};

// On the phone every menu the player can have is there, so the row of buttons is at its longest.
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
const FULL = {
  ...READY,
  audio: [opus(0, "eng"), opus(1, "deu")],
  image_subtitles: [
    { index: 0, language: "eng", name: "English", default: false, forced: false, external: false },
  ],
  chapters: [
    { start_ms: 0, end_ms: 60_000, title: "Opening", skip: "intro" },
    { start_ms: 60_000, end_ms: 600_000, title: "Part one", skip: null },
  ],
};

for (const [size, vp] of [
  ["desktop", { width: 1280, height: 800 }],
  ["phone", { width: 390, height: 844 }],
] as const) {
  test(`watch page ${size}: off by default, then shades a playing video with subtitles`, async ({
    page,
  }) => {
    test.setTimeout(240_000);
    await page.setViewportSize(vp);
    const info = fake("GET", "/stream/abc");
    const m = await mount(page, {
      "GET /stream/{id}": {
        ...info,
        id: "abc",
        phase: "ready",
        ready: size === "phone" ? FULL : READY,
      },
      "GET /positions/{key}": { __status: 404 },
      // The server's cast links are its own origin, as the page's CSP wants for media.
      "POST /stream/{id}/cast": {
        url: "http://app.test/cast/abc/1793000000/ab/master.m3u8",
        http_url: null,
        expires_at: 1793000000,
      },
    });
    await withPolicy(page);
    // The playlist never answers: the picture comes from a canvas stream set on the element below.
    await page.route("http://app.test/api/v1/stream/abc/master.m3u8**", () => {});
    await page.goto("/watch/abc");
    const shaderBtn = page.getByRole("button", { name: "Picture shader" });
    await expect(shaderBtn).toBeAttached({ timeout: 60_000 });
    await expect(page.locator("canvas")).toHaveCount(0);
    // A phone shows the picture from one edge of the page to the other (the screen's edges, where
    // no scrollbar takes room); a wide screen keeps it inside the page's margin.
    const edges = await page.evaluate(() => {
      const r = document.querySelector("video")!.getBoundingClientRect();
      const m = document.querySelector("main")!.getBoundingClientRect();
      return { left: r.left - m.left, right: m.right - r.right };
    });
    if (size === "phone") expect(edges).toEqual({ left: 0, right: 0 });
    else expect(Math.min(edges.left, edges.right)).toBeGreaterThan(8);
    // Every button of the row stays inside the player.
    const row = await page.evaluate(() => {
      const v = document.querySelector("video")!.getBoundingClientRect();
      return [...document.querySelectorAll("video ~ div button[aria-haspopup]")].map((b) => {
        const r = b.getBoundingClientRect();
        return {
          name: b.getAttribute("aria-label"),
          inside: r.left >= v.left && r.right <= v.right,
        };
      });
    });
    expect(row.length).toBeGreaterThanOrEqual(size === "phone" ? 6 : 3);
    expect(row.filter((b) => !b.inside)).toEqual([]);
    // Adding subtitles, casting and the shader are skin controls: in its bar, in that order just
    // before the settings button, drawn at the same size and inside the player.
    const fit = await page.evaluate(() => {
      const gear = document.querySelector(".video-controls-settings-button")!;
      const g = gear.getBoundingClientRect();
      const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
      const names = ["Add subtitles", "Play on another screen", "Picture shader"];
      const buttons = names.map((n) => document.querySelector(`button[aria-label="${n}"]`)!);
      const host = buttons[0]!.closest("[data-slot]")?.parentElement;
      return {
        next: host?.nextElementSibling === gear,
        order: [...(host?.querySelectorAll("button[aria-label]") ?? [])].map((b) =>
          b.getAttribute("aria-label"),
        ),
        each: buttons.map((b) => {
          const a = b.getBoundingClientRect();
          return {
            inBar: b.closest(".video-controls") !== null,
            size: [Math.round(a.width), Math.round(a.height)],
            level: Math.abs(a.top + a.height / 2 - (g.top + g.height / 2)) < 1,
            inside: a.left >= v.left && a.right <= v.right,
          };
        }),
        gear: [Math.round(g.width), Math.round(g.height)],
      };
    });
    const same = { inBar: true, size: fit.gear, level: true, inside: true };
    expect(fit).toEqual({
      next: true,
      order: ["Moments", "Add subtitles", "Play on another screen", "Picture shader"],
      each: [same, same, same],
      gear: fit.gear,
    });
    // Their menus open over the film like the shader's: inside the player above the bar, or as a
    // sheet on the screen when the player is too short.
    for (const name of ["Add subtitles", "Play on another screen"]) {
      const button = page.getByRole("button", { name, exact: true });
      const opened = page.getByRole("menu", { name });
      await expect(async () => {
        const b = (await button.boundingBox())!;
        await page.mouse.move(b.x + b.width / 2 - 2, b.y + b.height / 2);
        await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
        await button.click({ timeout: 2000 });
        await expect(opened).toBeVisible({ timeout: 2000 });
      }).toPass({ timeout: 60_000 });
      // Focus moved into the menu, so the arrow keys and Escape work from the keyboard.
      expect(await opened.evaluate((m) => m.contains(document.activeElement)), name).toBe(true);
      await page.screenshot({
        path: `/shots/bar-${name.split(" ")[0]!.toLowerCase()}-${size}.png`,
        animations: "disabled",
      });
      const at = await page.evaluate((n) => {
        const m = document.querySelector<HTMLElement>(`[role="menu"][aria-label="${n}"]`)!;
        const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
        const bar = document.querySelector(".video-controls")!.getBoundingClientRect();
        const r = m.getBoundingClientRect();
        return m.dataset.sheet === "true"
          ? r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight
          : r.left >= v.left && r.right <= v.right && r.top >= v.top && r.bottom <= bar.top + 1;
      }, name);
      expect(at, name).toBe(true);
      await page.keyboard.press("Escape");
      await expect(opened).toHaveCount(0);
    }

    // A moving test card as the film, and a subtitle track with one cue.
    await page.evaluate(() => {
      const video = document.querySelector("video")!;
      const src = document.createElement("canvas");
      src.width = 640;
      src.height = 360;
      const g = src.getContext("2d")!;
      let t = 0;
      const paint = () => {
        g.fillStyle = "#2050c0";
        g.fillRect(0, 0, 640, 360);
        g.fillStyle = "#f0f0f0";
        g.fillRect(40 + (t % 400), 120, 160, 120);
        g.strokeStyle = "#000";
        g.lineWidth = 3;
        g.strokeRect(40 + (t % 400), 120, 160, 120);
        t += 4;
        requestAnimationFrame(paint);
      };
      paint();
      video.srcObject = src.captureStream(30);
      video.muted = true;
      // The player may load its own source again meanwhile, which rejects this; it plays by autoplay.
      video.play().catch(() => {});
      const track = video.addTextTrack("subtitles", "English", "en");
      track.mode = "showing";
      track.addCue(new VTTCue(0, 10_000, "Hello <i>world</i>"));
    });
    await page.waitForFunction(() => (document.querySelector("video")?.readyState ?? 0) >= 2);

    const video = page.locator("video[aria-label]");
    const menu = page.getByRole("menu", { name: "Picture shader" });
    // The skin hides its controls (and the shader button in its bar) when the pointer rests, and
    // Playwright does not move the pointer onto a button it sees covered: move onto the button
    // first, as a viewer does, and press it there. Under a shader on the CPU rasterizer the bar can
    // hide again between two steps, so this is tried until the menu opens.
    const openMenu = async () => {
      await expect(async () => {
        const b = (await shaderBtn.boundingBox())!;
        await page.mouse.move(b.x + b.width / 2 - 2, b.y + b.height / 2);
        await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
        await shaderBtn.click({ timeout: 2000 });
        await expect(menu).toBeVisible({ timeout: 2000 });
      }).toPass({ timeout: 60_000 });
    };
    const pick = async (name: string) => {
      await openMenu();
      await menu.getByRole("menuitemradio", { name, exact: true }).click();
    };
    await openMenu();
    await expect(menu.getByRole("menuitemradio", { name: "Off" })).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await page.screenshot({ path: `/shots/shader-menu-${size}.png` });
    // The open menu stays inside the player, above its control bar; on the phone the player is too
    // short for it and it opens as a sheet inside the screen. Opening it scrolls nothing.
    const placed = await page.evaluate(() => {
      const m = document.querySelector<HTMLElement>('[role="menu"][aria-label="Picture shader"]')!;
      const v = document.querySelector("video[aria-label]")!.getBoundingClientRect();
      const bar = document.querySelector(".video-controls")!.getBoundingClientRect();
      const r = m.getBoundingClientRect();
      return {
        sheet: m.dataset.sheet === "true",
        inPlayer:
          r.left >= v.left && r.right <= v.right && r.top >= v.top && r.bottom <= bar.top + 1,
        onScreen: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
        scrollY,
      };
    });
    expect(placed).toEqual({
      sheet: size === "phone",
      inPlayer: size === "desktop",
      onScreen: true,
      scrollY: 0,
    });
    await menu.getByRole("menuitemradio", { name: "FSR 1.0", exact: true }).click();
    const canvas = page.locator("canvas[data-running='true']");
    await expect(canvas).toBeAttached({ timeout: 60_000 });

    // The canvas covers the video exactly and lets clicks through.
    const boxes = await page.evaluate(() => {
      const c = document.querySelector("canvas")!.getBoundingClientRect();
      const v = document.querySelector("video")!.getBoundingClientRect();
      return { c: [c.x, c.y, c.width, c.height], v: [v.x, v.y, v.width, v.height] };
    });
    expect(boxes.c.map(Math.round)).toEqual(boxes.v.map(Math.round));
    expect(await canvas.evaluate((el) => getComputedStyle(el).pointerEvents)).toBe("none");

    // Ours shows the cue, italics kept; the browser's own drawing of it is hidden meanwhile.
    await expect(video).toHaveAttribute("data-shaded", "");
    const cue = page.getByText("Hello world");
    await expect(cue).toBeVisible();
    await expect(cue.locator("i")).toHaveText("world");
    await page.waitForTimeout(1500);
    await page.screenshot({ path: `/shots/shader-on-${size}.png` });

    // What is on screen comes from the canvas: with the video element itself made invisible, the
    // shaded test card (blue around a light box) is still there, and it moves.
    await video.evaluate((v) => (v.style.opacity = "0"));
    await page.waitForTimeout(1000);
    const shot = await page.screenshot({ clip: (await canvas.boundingBox())! });
    const colours = await page.evaluate(async (b64) => {
      const img = new Image();
      img.src = `data:image/png;base64,${b64}`;
      await img.decode();
      const c = document.createElement("canvas");
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext("2d")!;
      g.drawImage(img, 0, 0);
      const d = g.getImageData(0, 0, c.width, c.height).data;
      let blue = 0;
      let light = 0;
      for (let i = 0; i < d.length; i += 4) {
        if (d[i + 2]! > 150 && d[i]! < 80) blue++;
        if (d[i]! > 200 && d[i + 1]! > 200 && d[i + 2]! > 200) light++;
      }
      return { blue: blue / (d.length / 4), light: light / (d.length / 4) };
    }, shot.toString("base64"));
    expect(colours.blue).toBeGreaterThan(0.3);
    expect(colours.light).toBeGreaterThan(0.02);
    await page.screenshot({ path: `/shots/shader-canvas-only-${size}.png` });
    const before = await canvas.screenshot();
    await page.waitForTimeout(1000);
    expect((await canvas.screenshot()).equals(before)).toBe(false);
    await video.evaluate((v) => (v.style.opacity = ""));

    // The menu is still reachable over the canvas; Anime4K A runs too, then off removes the canvas.
    await pick("Anime4K A");
    await expect(page.locator("canvas[data-running='true']")).toBeAttached({ timeout: 120_000 });
    await page.waitForTimeout(3000);
    await expect(page.getByRole("status").filter({ hasText: "Shader off" })).toHaveCount(0);
    await page.screenshot({ path: `/shots/shader-a4k-${size}.png` });

    // The pick is remembered for this release.
    expect(await page.evaluate(() => localStorage.getItem("predatarr.watch.shader.v1"))).toBe(
      JSON.stringify({ "shader-test": "a4k-a" }),
    );
    await pick("Off");
    await expect(page.locator("canvas")).toHaveCount(0);
    await expect(video).not.toHaveAttribute("data-shaded", "");

    expect(
      m.problems.filter((p) => /Refused|Content Security Policy|pageerror|shader/i.test(p)),
    ).toEqual([]);
  });
}
