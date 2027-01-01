const { test, expect, fits } = require("./app");

test.describe("signed out", () => {
  test.use({ storageState: { cookies: [], origins: [] } });

  test("a page asks to sign in, and a wrong password is refused", async ({ page }) => {
    await page.goto("/settings");
    await expect(page).toHaveURL(/\/login/);
    await page.locator("[name=username]").fill("demo");
    await page.locator("[name=password]").fill("not the password");
    await page.locator("[name=password]").press("Enter");
    await expect(page.getByRole("alert")).toBeVisible();
    await page.goto("/");
    await expect(page).toHaveURL(/\/login/);
  });
});

test("the accounts are listed with their rights", async ({ page }) => {
  await page.goto("/users");
  const row = (name) => page.locator("#users tbody tr", { hasText: name });
  await expect(row("alice")).toContainText("Global admin");
  await expect(row("bruno")).toContainText("SABnzbd, qBittorrent");
  await expect(row("felix")).toContainText("Viewer");
  await fits(page);
});

test("a viewer sees the chosen instance, and nothing to change", async ({ page, browser, baseURL }, info) => {
  const name = `tester-${info.project.name}-${Date.now()}`, password = `${Math.random()}-${Math.random()}`;
  await page.goto("/users");
  await page.locator("#add-user").click();
  const dialog = page.locator("#user-dialog");
  await dialog.locator("[name=username]").fill(name);
  await dialog.locator("[name=password]").fill(password);
  await dialog.getByText("Viewer", { exact: true }).click();
  await dialog.getByLabel("SABnzbd 2").check();
  await dialog.locator(".btn.primary").click();
  const row = page.locator("#users tbody tr", { hasText: name });
  await expect(row).toBeVisible();

  const other = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const theirs = await other.newPage();
  await theirs.goto("/login");
  await theirs.locator("[name=username]").fill(name);
  await theirs.locator("[name=password]").fill(password);
  await theirs.locator("[name=password]").press("Enter");
  await expect(theirs.locator("#fleet tbody tr")).toHaveCount(1);
  await expect(theirs.locator("#fleet")).toContainText("SABnzbd 2");
  await expect(theirs.locator('.side-nav a[href="/search"], .side-nav a[href="/settings"]')).toHaveCount(0);
  for (const path of ["/settings", "/users", "/search"]) expect((await theirs.goto(path)).status(), path).toBe(403);
  await other.close();

  await row.getByRole("button", { name: /Actions/ }).click();
  await row.getByRole("button", { name: "Delete" }).click();
  await page.locator("#remove-dialog .btn.danger").click();
  await expect(row).toHaveCount(0);
});
