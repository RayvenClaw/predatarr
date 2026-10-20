import { expect, type Page } from "@playwright/test";

/**
 * Instance cards side by side on the dashboard start each section at the same height: the
 * tiles, the hunting block and the buttons, however much one card holds above them.
 */
export async function expectDashboardAligned(page: Page) {
  const cards = page.locator('main section[aria-labelledby^="inst-"]');
  await expect(cards.nth(1)).toBeVisible();
  const [a, b] = [cards.nth(0), cards.nth(1)];
  const top = async (l: ReturnType<Page["locator"]>) => (await l.boundingBox())?.y ?? NaN;
  // Only cards in one row share heights; a narrow screen stacks them.
  expect(await top(a)).toBe(await top(b));
  for (const pick of [
    (c: typeof a) => c.getByRole("heading", { name: "By status" }),
    (c: typeof a) => c.getByRole("heading", { name: "Actionable by kind" }),
    (c: typeof a) => c.getByRole("heading", { name: "Hunting" }),
    (c: typeof a) => c.getByRole("meter").last(),
    (c: typeof a) => c.getByRole("link", { name: "Details →" }),
  ]) {
    expect(Math.abs((await top(pick(a))) - (await top(pick(b))))).toBeLessThan(1);
  }
}
