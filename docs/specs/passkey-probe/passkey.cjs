// Passkeys in a real Chromium with a virtual authenticator (SPEC §8.1): add one in Settings with
// the password, sign out, sign in with it, then remove it and see that it no longer signs in.
const { chromium } = require("@playwright/test");
const BASE = process.env.BASE || "http://localhost:9797";
const PASSWORD = process.env.PASSWORD;
const SHOTS = process.env.SHOTS || "/shots";
const fails = [];
const check = (ok, what, extra) => {
  console.log(ok ? "ok  " : "FAIL", what, extra === undefined ? "" : JSON.stringify(extra));
  if (!ok) fails.push(what);
};

(async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  page.on("pageerror", (e) => errors.push(String(e)));
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  const { authenticatorId } = await cdp.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });

  await page.goto(BASE + "/");
  await page.getByLabel("Username").fill("admin");
  await page.getByLabel("Password").fill(PASSWORD);
  check(await page.getByRole("button", { name: "Sign in with a passkey" }).isVisible(), "the sign-in page offers a passkey at a name");
  await page.screenshot({ path: SHOTS + "/1-login.png" });
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await page.getByRole("heading", { name: "Dashboard" }).waitFor();

  await page.goto(BASE + "/settings/account");
  const card = page.getByRole("region", { name: "Passkeys" });
  await card.getByRole("button", { name: "Add a passkey" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill("Probe key");
  await dialog.getByLabel("Password").fill(PASSWORD);
  await page.screenshot({ path: SHOTS + "/2-add.png" });
  await dialog.getByRole("button", { name: "Continue" }).click();
  await card.getByRole("rowheader", { name: /Probe key/ }).waitFor({ timeout: 15000 });
  check(true, "a passkey made by the authenticator is accepted and listed");
  const creds = await cdp.send("WebAuthn.getCredentials", { authenticatorId });
  check(creds.credentials.length === 1 && creds.credentials[0].isResidentCredential, "the authenticator holds one discoverable credential", creds.credentials.map((c) => ({ rp: c.rpId, resident: c.isResidentCredential, count: c.signCount })));
  check(creds.credentials[0].rpId === "localhost", "it is for this site's name", creds.credentials[0].rpId);
  await page.screenshot({ path: SHOTS + "/3-listed.png", fullPage: true });

  // A second one on the same authenticator is refused by the device (excludeCredentials).
  await card.getByRole("button", { name: "Add a passkey" }).click();
  await dialog.getByLabel("Password").fill(PASSWORD);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByText(/already holds a passkey/).waitFor({ timeout: 15000 });
  check(true, "the device refuses a second passkey for the same account");
  await dialog.getByRole("button", { name: "Cancel" }).click();

  // Sign out, then in with the passkey alone.
  await context.clearCookies();
  await page.goto(BASE + "/");
  await page.getByRole("button", { name: "Sign in with a passkey" }).click();
  await page.getByRole("heading", { name: "Dashboard" }).waitFor({ timeout: 15000 });
  check(true, "the passkey signs in without a name or password");
  await page.goto(BASE + "/settings/account");
  await card.getByRole("rowheader", { name: /Probe key/ }).waitFor();
  const used = await card.getByRole("row", { name: /Probe key/ }).getByRole("cell").nth(1).innerText();
  check(used.trim() !== "—", "the list says when it was last used", used);
  await page.screenshot({ path: SHOTS + "/4-after-passkey-login.png", fullPage: true });

  // A phone-sized page: the card stays inside it.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(300);
  const wide = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth + 1);
  check(!wide, "the account page does not scroll sideways at 390 px");
  await card.scrollIntoViewIfNeeded();
  await page.screenshot({ path: SHOTS + "/5-phone.png" });
  await page.setViewportSize({ width: 1280, height: 900 });

  // Removed on the server, the credential still on the device signs nobody in.
  await card.getByRole("button", { name: "Remove Probe key" }).click();
  await page.getByRole("button", { name: "Remove passkey" }).click();
  await card.getByRole("rowheader", { name: /Probe key/ }).waitFor({ state: "detached" });
  await context.clearCookies();
  await page.goto(BASE + "/");
  await page.getByRole("button", { name: "Sign in with a passkey" }).click();
  await page.getByText("That passkey could not be used to sign in.").waitFor({ timeout: 15000 });
  check(true, "a removed passkey is refused with the generic answer");
  await page.screenshot({ path: SHOTS + "/6-refused.png" });

  const real = errors.filter((e) => !/401|Failed to load resource/.test(e));
  check(real.length === 0, "no console errors", real);
  await browser.close();
  console.log(fails.length ? `${fails.length} failed` : "all checks passed");
  process.exit(fails.length ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
