const { test, expect, fits } = require("./app");

const rows = "#found tbody tr";

const search = async (page, words) => {
  await page.goto("/search");
  await page.locator(".search-bar [name=q]").fill(words);
  await page.locator(".ask .primary").click();
  await expect(page.locator(rows).first()).toBeVisible({ timeout: 20_000 });
};
const ofType = (page, label) => page.locator(".search-bar .choice", { hasText: label }).click();

test("the results of every indexer come together, and fit the screen", async ({ page }) => {
  await search(page, "blue hills");
  await expect(page.locator(`${rows} .badge.torrent`).first()).toBeVisible();
  await expect(page.locator(`${rows} .badge.nzb`).first()).toBeVisible();
  await fits(page);
});

test("a type narrows the results and the indexers, without a new search", async ({ page }) => {
  await search(page, "blue hills");
  let searches = 0;
  page.on("request", (r) => { if (r.method() === "POST" && r.url().endsWith("/search")) searches++; });
  await ofType(page, "NZB");
  await expect(page.locator(`${rows} .badge.torrent`)).toHaveCount(0);
  await expect(page.locator(rows).first()).toBeVisible();
  await page.locator('[popovertarget="sources"]').click();
  const names = page.locator("#sources label:visible");
  await expect(names.filter({ hasText: "Prowlarr" }).first()).toBeVisible();
  await expect(names.filter({ hasText: "Jackett" })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.locator("#reset-filters").click();
  await expect(page.locator(`${rows} .badge.torrent`).first()).toBeVisible();
  expect(searches).toBe(0);
});

test("the results are still there when coming back", async ({ page }) => {
  await search(page, "lighthouse");
  await ofType(page, "Torrent");
  await expect(page.locator(`${rows} .badge.nzb`)).toHaveCount(0);
  const count = await page.locator(rows).count();
  await page.goto("/");
  await page.goto("/search");
  await expect(page.locator(".search-bar [name=q]")).toHaveValue("lighthouse");
  await expect(page.locator(rows)).toHaveCount(count);
  await expect(page.locator(`${rows} .badge.nzb`)).toHaveCount(0);
});

test("a torrent is offered to qBittorrent alone, and sent there", async ({ page }) => {
  // Never the same twice: qBittorrent refuses a torrent it already has.
  await search(page, `meadow ${Date.now()}`);
  await ofType(page, "Torrent");
  await expect(page.locator(`${rows} .badge.nzb`)).toHaveCount(0);
  await page.locator(`${rows} [data-dialog="send-dialog"]`).first().click();
  const dialog = page.locator("#send-dialog");
  const offered = dialog.locator("#send-instance option");
  await expect(offered).toHaveCount(2);
  for (const name of await offered.allInnerTexts()) expect(name).toContain("qBittorrent");
  await dialog.locator(".btn.primary").click();
  await expect(dialog).toBeHidden();
  await expect(page.locator("#messages")).not.toBeEmpty();
});

test("the cross empties the search", async ({ page }) => {
  await page.goto("/search");
  await expect(page.locator(".search-bar [name=q]")).toHaveAttribute("required", "");
  await page.locator(".search-bar [name=q]").fill("blue hills");
  await page.locator("#clear-search").click();
  await expect(page.locator(".search-bar [name=q]")).toHaveValue("");
});
