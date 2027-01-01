// The pages of the demo in two browsers: Chromium on a computer, WebKit as on an iPhone. How to run them: README.md.
const { defineConfig, devices } = require("@playwright/test");
const { join } = require("node:path");

const given = process.env.OXYDECK_TEST_URL;
const url = given || "http://127.0.0.1:8180";
// To watch them: a pause before each action, in milliseconds.
const slow = Number(process.env.OXYDECK_TEST_SLOW) || 0;
const signedIn = { storageState: join(__dirname, ".auth.json") };

module.exports = defineConfig({
  testDir: __dirname,
  // One demo for all: two tests at once would change it under each other.
  workers: 1,
  timeout: slow ? 300_000 : 30_000,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["list"], ["github"], ["html", { open: "never" }]] : "list",
  use: { launchOptions: { slowMo: slow }, baseURL: url, locale: "en-US", colorScheme: "dark", trace: "retain-on-failure", screenshot: "only-on-failure" },
  projects: [
    { name: "sign in", testMatch: "session.setup.js" },
    { name: "computer", dependencies: ["sign in"], use: { ...devices["Desktop Chrome"], viewport: { width: 1500, height: 900 }, ...signedIn } },
    { name: "phone", dependencies: ["sign in"], use: { ...devices["iPhone 14"], ...signedIn } },
  ],
  // A demo of its own, beside the usual one: other ports, and a database of its own.
  webServer: given
    ? undefined
    : {
        command: "dev/run.sh demo",
        cwd: join(__dirname, "../.."),
        url: `${url}/healthz`,
        timeout: 600_000,
        gracefulShutdown: { signal: "SIGTERM", timeout: 5_000 },
        env: {
          OXYDECK_LISTEN: "127.0.0.1:8180",
          OXYDECK_PUBLIC_URL: url,
          OXYDECK_MOCK_PORT: "8185",
          OXYDECK_DATA_DIR: join(__dirname, "../../target/browser-tests"),
          OXYDECK_POLL_SECS: "2",
        },
      },
});
