const { test, expect, scrolled } = require("./app");

test("the explanation of the stuck torrents shows on demand, inside the screen", async ({ page, phone }) => {
  await page.goto("/settings");
  const mark = page.locator("#reannounce-what");
  await mark.scrollIntoViewIfNeeded();
  const opacity = () => mark.evaluate((e) => Number(getComputedStyle(e, "::after").opacity));
  expect(await opacity()).toBe(0);
  await (phone ? mark.tap() : mark.hover());
  await expect.poll(opacity).toBe(1);
  await expect(mark).toHaveAttribute("data-why", /once an hour\nSome private trackers/);
});

test("the key of an indexer never comes back to the page", async ({ page }) => {
  await page.goto("/settings?open=indexers#indexers");
  const menu = page.locator("#indexers").getByRole("button", { name: /Actions/ }).first();
  await menu.click();
  await page.locator("#indexers .account-item:visible", { hasText: "Edit" }).click();
  const dialog = page.locator("#source-dialog");
  await expect(dialog.locator("[name=url]")).toHaveValue(/^http/);
  await expect(dialog.locator("[name=key]")).toHaveValue("");
  expect(await page.content()).not.toContain("demo-prowlarr");
  await dialog.getByRole("button", { name: "Test connection" }).click();
  await expect(dialog.locator("#source-result")).not.toBeEmpty();
  await expect(dialog.locator("#source-result .alert")).toHaveCount(0);
  await dialog.locator("[data-close]").click();
});

test("the units change without reloading or moving the page", async ({ page }) => {
  await page.setViewportSize({ width: page.viewportSize().width, height: 500 });
  await page.goto("/account");
  const units = page.locator("[name=units]");
  await units.nth(1).scrollIntoViewIfNeeded();
  await page.evaluate(() => { window.same = true; });
  const before = await scrolled(page);
  for (const n of [1, 0]) {
    const saved = page.waitForResponse((r) => r.url().endsWith("/account/units"));
    await units.nth(n).click();
    await saved;
    await expect(units.nth(n)).toHaveAttribute("aria-pressed", "true");
  }
  expect(await page.evaluate(() => window.same)).toBe(true);
  expect(Math.abs((await scrolled(page)) - before)).toBeLessThan(2);
});
