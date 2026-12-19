// Browser tests of the main flows (e2e/*.spec.ts), against the real stack: the API, the worker and the mock platform
// must be running (scripts/start-all.ps1). The web app is started here unless one already answers.
//   pnpm --filter mtm-web e2e            headless
//   pnpm --filter mtm-web e2e --headed   to watch
import { defineConfig, devices } from "@playwright/test";

const web = process.env.MTM_WEB ?? "http://localhost:3000";

export default defineConfig({
  testDir: "./e2e",
  // One at a time: the assignment test changes settings every page shares.
  workers: 1,
  fullyParallel: false,
  timeout: 60_000,
  expect: { timeout: 15_000 },
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: {
    baseURL: web,
    locale: "vi-VN",
    timezoneId: "Asia/Ho_Chi_Minh",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"], viewport: { width: 1440, height: 900 } } }],
  webServer: {
    command: "pnpm dev",
    url: web,
    reuseExistingServer: true,
    timeout: 120_000,
  },
});
