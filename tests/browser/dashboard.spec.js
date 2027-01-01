const { test, expect, refreshed, scrolled, fits } = require("./app");

test("every page fits the screen", async ({ page }) => {
  for (const path of ["/", "/search", "/instances", "/users", "/settings", "/account"]) {
    expect((await page.goto(path)).status(), path).toBe(200);
    await fits(page);
  }
});

test("the four instances show, and the limits as the screen allows", async ({ page, phone }) => {
  await page.goto("/");
  await expect(page.locator("#fleet tbody tr")).toHaveCount(4);
  const row = page.locator("#fleet tbody tr", { has: page.getByRole("link", { name: "qBittorrent", exact: true }) });
  await expect(row.getByText("Limits active")).toBeVisible({ visible: phone });
  await expect(row.getByText("DL limit")).toBeVisible({ visible: !phone });
  await expect(row.getByText("UP limit")).toBeVisible({ visible: !phone });
});

test("the page stays where it is while it refreshes", async ({ page }) => {
  await page.setViewportSize({ width: page.viewportSize().width, height: 500 });
  await page.goto("/");
  await page.locator("#overview").scrollIntoViewIfNeeded();
  await page.waitForTimeout(500);
  const before = await scrolled(page);
  expect(before).toBeGreaterThan(100);
  await refreshed(page, "/", 3);
  await page.waitForTimeout(1000);
  expect(await scrolled(page)).toBe(before);
});

test("a jump to the top after a refresh is undone, a smaller move is not", async ({ page }) => {
  await page.setViewportSize({ width: page.viewportSize().width, height: 500 });
  await page.goto("/");
  const after = async (y) => {
    await page.evaluate(() => scrollTo({ top: 400, behavior: "instant" }));
    await page.waitForTimeout(500);
    return page.evaluate((y) => new Promise((done) => {
      const swapped = (e) => {
        if (e.detail.target.id !== "fleet" && e.target.id !== "fleet") return;
        document.removeEventListener("htmx:afterSettle", swapped);
        scrollTo({ top: y, behavior: "instant" });
        setTimeout(() => done(Math.round(scrollY)), 400);
      };
      document.addEventListener("htmx:afterSettle", swapped);
    }), y);
  };
  expect(await after(0)).toBe(400);
  expect(await after(300)).toBe(300);
});

test("the bell opens the warnings without leaving the page", async ({ page }) => {
  await page.goto("/");
  await page.locator("#fleet [data-bell]").first().click();
  const dialog = page.locator("#warnings-dialog");
  await expect(dialog.locator(".warnings li").first()).toBeVisible();
  await expect(page).toHaveURL(/\/$/);
  await dialog.locator("[data-close]").first().click();
  await expect(dialog).toBeHidden();
});

test("the menu leads to an instance, and its list folds", async ({ page, phone }) => {
  await page.goto("/");
  if (phone) await page.locator(".topbar .burger").click();
  const link = page.locator("#side-list a", { hasText: "SABnzbd 2" });
  await expect(link).toBeVisible();
  await page.locator("#fold-instances").click();
  await expect(page.locator("#fold-instances")).toHaveAttribute("aria-expanded", "false");
  await expect(link).toBeHidden();
  await page.locator("#fold-instances").click();
  await link.click();
  await expect(page.locator("h1")).toContainText("SABnzbd 2");
});

test("a column moves with the keyboard, and stays there", async ({ page, phone }) => {
  test.skip(phone, "a phone shows no columns");
  await page.goto("/");
  const keys = () => page.locator("#fleet th[data-col]").evaluateAll((all) => all.map((th) => th.dataset.col));
  const before = await keys();
  await page.locator("#col-fleet-down").press("ArrowRight");
  const moved = [before[1], before[0], ...before.slice(2)];
  await expect.poll(keys).toEqual(moved);
  await page.reload();
  expect(await keys()).toEqual(moved);
  await refreshed(page, "/");
  await expect.poll(keys).toEqual(moved);
});

test("the chart zooms, and comes back", async ({ page, phone }) => {
  test.skip(phone, "WebKit gives no way to slide a finger from a test");
  await page.goto("/");
  const over = page.locator(".total .u-over");
  await expect(over).toBeVisible();
  const box = await over.boundingBox();
  const plot = page.locator(".total .plot");
  await page.mouse.move(box.x + box.width * 0.3, box.y + 50);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.7, box.y + 50, { steps: 8 });
  await page.mouse.up();
  await expect(plot).toHaveClass(/held/);
  await over.dblclick();
  await expect(plot).not.toHaveClass(/held/);
});
