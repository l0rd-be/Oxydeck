const { test, expect, openInstance, openTorrents, fits } = require("./app");

const rows = "#queue tbody tr";

test("the choices of the torrents filter the list", async ({ page, phone }) => {
  await openTorrents(page, phone);
  const shown = async (id) => {
    await page.locator(`#${id}`).click();
    await expect(page.locator(`#${id}`)).toHaveAttribute("aria-current", "true");
  };
  const all = await page.locator(rows).count();
  await shown("show-seeding");
  await expect.poll(() => page.locator(rows).count()).toBeLessThan(all);
  await expect(page).toHaveURL(/show=seeding/);
  await shown("show-all");
  await expect.poll(() => page.locator(rows).count()).toBe(all);
  await fits(page);
});

test("a torrent is found by its name", async ({ page, phone }) => {
  await openTorrents(page, phone);
  const all = await page.locator(rows).count();
  await page.locator("#open-find").click();
  await page.locator("#find-torrent").fill("lighthouse");
  await expect.poll(() => page.locator(rows).count()).toBeLessThan(all);
  for (const text of await page.locator(rows).allInnerTexts()) expect(text).toMatch(/lighthouse/i);
});

test("a torrent pauses and resumes", async ({ page, phone }) => {
  await openTorrents(page, phone);
  const row = page.locator(rows, { hasText: "Downloading" }).first();
  const id = (await row.locator("[data-pick]").getAttribute("data-pick"));
  const act = async (name) => {
    if (phone) await page.locator(`#more-acts-${id}`).click();
    await page.locator(`#act-${id}`).and(page.getByRole("button", { name: new RegExp(`^${name}`) })).click();
  };
  await act("Pause");
  const same = page.locator(rows, { has: page.locator(`[data-pick="${id}"]`) });
  await expect(same).toContainText("Paused");
  await act("Resume");
  await expect(same).not.toContainText("Paused");
});

test("the trackers of a torrent show their host alone", async ({ page, phone }) => {
  await openTorrents(page, phone);
  const id = await page.locator(rows).first().locator("[data-pick]").getAttribute("data-pick");
  await page.locator(phone ? `#more-acts-${id}` : `#more-${id}`).click();
  await page.locator(`#contacts-${id}`).click();
  const dialog = page.locator("#trackers-dialog");
  await expect(dialog.locator(".trackers li").first()).toBeVisible();
  // The fake one repeats its key in its refusal: it is taken out.
  await expect(dialog).toContainText("Unknown passkey …");
  await expect(dialog).not.toContainText(/https?:|PERSONALKEY/);
});

test("ticked torrents can be deleted together, and nothing goes without a yes", async ({ page, phone }) => {
  await openTorrents(page, phone);
  const before = await page.locator(rows).count();
  await page.locator("#queue [data-pick]").nth(0).check();
  await page.locator("#queue [data-pick]").nth(1).check();
  await expect(page.locator("#delete-picked [data-picked-count]")).toHaveText("2");
  await page.locator("#delete-picked").click();
  const dialog = page.locator("dialog[open]");
  await expect(dialog.getByRole("checkbox")).not.toBeChecked();
  await dialog.locator("[data-close]").click();
  await page.locator("#unpick").click();
  await expect(page.locator("#delete-picked")).toBeHidden();
  expect(await page.locator(rows).count()).toBe(before);
});

test("the pages of the history turn without moving the buttons", async ({ page }) => {
  await openInstance(page, "SABnzbd");
  const next = page.locator("#ended-next"), previous = page.locator("#ended-previous");
  await next.scrollIntoViewIfNeeded();
  await expect(previous).toBeDisabled();
  await page.waitForTimeout(500);
  const before = await next.boundingBox();
  await next.click();
  await expect(previous).toBeEnabled();
  await page.waitForTimeout(700);
  const after = await next.boundingBox();
  expect(Math.abs(after.x - before.x)).toBeLessThan(2);
  expect(Math.abs(after.y - before.y)).toBeLessThan(2);
  await previous.click();
  await expect(previous).toBeDisabled();
});
