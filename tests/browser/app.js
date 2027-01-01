// What the tests share. A script error in any page fails the test that met it.
const base = require("@playwright/test");

const test = base.test.extend({
  page: async ({ page }, use) => {
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await use(page);
    base.expect(errors, "script errors").toEqual([]);
  },
  /** Whether the page is the one of a phone. */
  phone: async ({}, use, info) => use(info.project.name === "phone"),
});

/** Opens the page of an instance of the demo, by its name on the dashboard. */
const openInstance = async (page, name) => {
  await page.goto("/");
  await page.locator("#fleet").getByRole("link", { name, exact: true }).click();
  await base.expect(page.locator("h1")).toContainText(name);
};

/** The torrents of an instance: folded at first on a phone. */
const openTorrents = async (page, phone) => {
  await openInstance(page, "qBittorrent");
  if (phone) await page.locator("#fold-queue").click();
  await base.expect(page.locator("#queue tbody tr").first()).toBeVisible();
};

/** Waits for the page to refresh a part of itself, `times` times. */
const refreshed = (page, path, times = 1) =>
  page.waitForEvent("response", { predicate: (r) => new URL(r.url()).pathname === path && r.request().headers()["hx-request"] && --times <= 0, timeout: 20_000 });

const scrolled = (page) => page.evaluate(() => Math.round(scrollY));

/** Nothing sticks out of the screen sideways. */
const fits = async (page) =>
  base.expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth), "wider than the screen").toBeLessThanOrEqual(0);

module.exports = { test, expect: base.expect, openInstance, openTorrents, refreshed, scrolled, fits };
