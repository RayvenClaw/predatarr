// Renders the app icons in public/ from public/favicon.svg, so they follow the logo. The results are
// committed: the image build has no browser. Run it again after changing the logo, in the Playwright
// image (compose.test.yaml, `ui` service):
//
//   node scripts/render-icons.mjs public
//
// Chromium writes them about four times too large, so recompress them, without changing a pixel,
// in a throwaway container before committing:
//
//   docker run --rm -v "$PWD/public":/w:Z -w /w alpine:3.24 \
//     sh -c 'apk add -q --no-cache oxipng && oxipng -q -o max --strip safe *.png'
//
// The plain icons keep the logo's rounded corners. A maskable icon and Apple's are filled to the edge,
// because the device cuts its own shape: Android masks to a circle or squircle inside the middle 80 %,
// and iOS paints transparent corners black.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { argv, exit } from "node:process";
import { chromium } from "@playwright/test";

const ICONS = [
  { file: "icon-192.png", size: 192, shape: "plain" },
  { file: "icon-512.png", size: 512, shape: "plain" },
  { file: "icon-maskable-192.png", size: 192, shape: "maskable" },
  { file: "icon-maskable-512.png", size: 512, shape: "maskable" },
  { file: "apple-touch-icon.png", size: 180, shape: "apple" },
];

/** The logo, redrawn to fill its canvas for a shape the device cuts itself. */
function filled(svg, shape) {
  // Square corners, and the strokes scaled about the centre: maskable keeps them in the safe zone.
  const scale = shape === "maskable" ? 0.72 : 0.86;
  const offset = (32 - 32 * scale) / 2;
  return svg
    .replace(' rx="9"', "")
    .replace("<path ", `<path transform="translate(${offset} ${offset}) scale(${scale})" `);
}

if (argv.length !== 3) {
  console.error("usage: node scripts/render-icons.mjs <public dir>");
  exit(2);
}
const dir = argv[2];
const logo = readFileSync(join(dir, "favicon.svg"), "utf8");
const browser = await chromium.launch();
try {
  for (const { file, size, shape } of ICONS) {
    const page = await browser.newPage({ viewport: { width: size, height: size } });
    const svg = shape === "plain" ? logo : filled(logo, shape);
    await page.setContent(
      `<!doctype html><style>html,body{margin:0;background:transparent}svg{display:block;width:${size}px;height:${size}px}</style>${svg}`,
    );
    await page.screenshot({ path: join(dir, file), omitBackground: true });
    await page.close();
    console.log(`render-icons: ${file}`);
  }
} finally {
  await browser.close();
}
