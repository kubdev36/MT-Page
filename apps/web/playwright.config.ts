// Browser tests of the main flows (e2e/*.spec.ts), against the real stack: the API, the worker and the mock platform
// must be running (scripts/start-all.ps1). The web app is started here unless one already answers.
//   pnpm --filter mtm-web e2e            headless
//   pnpm --filter mtm-web e2e --headed   to watch
// MTM_WEB_SERVER=start runs the production build (pnpm --filter mtm-web build first), as users get it: CI does. The
// default, next dev, mounts the pages twice (React's StrictMode) and compiles a page on its first visit.
import { defineConfig, devices } from "@playwright/test";

const web = process.env.MTM_WEB ?? "http://localhost:3000";
const built = process.env.MTM_WEB_SERVER === "start";
// The port of MTM_WEB: the test stack (scripts/test-stack.ps1) serves its web app on 3100.
const port = new URL(web).port || "3000";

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
    command: built ? `pnpm exec next start --port ${port}` : `pnpm exec next dev --port ${port}`,
    url: web,
    reuseExistingServer: true,
    timeout: 120_000,
  },
});
