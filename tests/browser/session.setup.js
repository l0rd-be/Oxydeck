const { test, expect } = require("@playwright/test");

// Signs in once, and waits for the demo to have set its instances, its indexers and its accounts.
test("sign in to the demo", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto("/login");
  await page.locator("[name=username]").fill("demo");
  await page.locator("[name=password]").fill("demo");
  await page.locator("[name=password]").press("Enter");
  await expect(page.locator("h1")).toHaveText("Dashboard");
  await expect(async () => {
    await page.goto("/users");
    await expect(page.locator(".account-name", { hasText: "felix" })).toBeVisible({ timeout: 500 });
  }).toPass({ timeout: 60_000 });
  await expect(async () => {
    await page.goto("/");
    await expect(page.locator('#fleet tr[data-state="online"]')).toHaveCount(4, { timeout: 500 });
  }).toPass({ timeout: 30_000 });
  await page.context().storageState({ path: test.info().project.use.storageState ?? `${__dirname}/.auth.json` });
});
