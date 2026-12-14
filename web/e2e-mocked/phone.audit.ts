import { expect, test, type Locator } from "@playwright/test";
import { mount } from "./harness";

// A phone, in the browser and as the installed app: the menu drawer and the side sheets are as
// tall as the screen and scroll inside, so nothing past the screen's lower edge is out of reach.
// Both grew to their content's height before (the browser's `height: fit-content` on a dialog),
// and the menu ended at "Instances" on a 664 px tall screen.
test.use({ hasTouch: true, isMobile: true });

/** The dialog stays within the screen, and what it holds scrolls instead. */
async function fitsScreen(dialog: Locator) {
  const m = await dialog.evaluate((el) => ({
    top: el.getBoundingClientRect().top,
    bottom: el.getBoundingClientRect().bottom,
    screen: innerHeight,
  }));
  expect(m.top).toBeGreaterThanOrEqual(0);
  expect(m.bottom).toBeLessThanOrEqual(m.screen + 0.5);
}

for (const [name, size] of [
  ["phone", { width: 390, height: 844 }],
  ["short phone", { width: 390, height: 664 }],
  ["phone on its side", { width: 844, height: 390 }],
] as const) {
  test(`${name}: the menu reaches its last page`, async ({ page }) => {
    await page.setViewportSize(size);
    await mount(page);
    await page.goto("/");
    // On its side the phone is wide enough for the sidebar, which has no menu button.
    const menu = page.getByRole("button", { name: /Open menu/ });
    const drawer = size.width < 768 ? page.getByRole("dialog") : page.getByRole("complementary");
    if (size.width < 768) {
      await menu.click();
      await expect(drawer).toBeVisible();
      // The slide-in has ended once the drawer stands at the left edge.
      await expect.poll(() => drawer.evaluate((el) => el.getBoundingClientRect().left)).toBe(0);
    } else await expect(menu).toBeHidden();
    await fitsScreen(drawer);

    const nav = drawer.getByRole("navigation", { name: "Main" });
    // Each task opens by itself; open them all so the list is at its longest.
    const folded = nav.locator('button[aria-expanded="false"]');
    while (await folded.count()) await folded.first().click();
    const last = nav.getByRole("link").last();
    // A swipe up the list, as a thumb does it: the list scrolls, not the page behind.
    const box = (await nav.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height - 10);
    await page.mouse.wheel(0, 4000);
    await expect
      .poll(() => nav.evaluate((el) => el.scrollTop + el.clientHeight >= el.scrollHeight - 1))
      .toBe(true);
    await expect(last).toBeInViewport();
    // The account box with Sign out stays on screen below the list.
    await expect(drawer.getByRole("button", { name: /sign out/i })).toBeInViewport();

    const href = (await last.getAttribute("href"))!;
    await last.click();
    await expect(page).toHaveURL(new RegExp(`${href}$`));
    if (size.width < 768) await expect(drawer).toBeHidden();
    await page.screenshot({ path: `${process.env.SHOTS ?? "/tmp"}/phone-menu-${size.height}.png` });
  });
}

test("short phone: an item's side sheet scrolls to its end", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 664 });
  await mount(page);
  await page.goto("/findings?item=1");
  const sheet = page.getByRole("dialog");
  await expect(sheet).toBeVisible();
  await fitsScreen(sheet);
  // The sheet holds more than the screen, so it scrolls.
  const m = await sheet.evaluate((el) => ({ height: el.scrollHeight, shown: el.clientHeight }));
  expect(m.height).toBeGreaterThan(m.shown);
});
