import { defineConfig, devices } from "@playwright/test";

// Browser tests of the whole system. They need `docker compose --profile idp up -d --wait`.
export default defineConfig({
  testDir: "e2e",
  // The steps build on each other, against one database.
  workers: 1,
  // One long journey, with an accessibility scan of every screen on the way.
  timeout: 120_000,
  forbidOnly: Boolean(process.env.CI),
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: { baseURL: "http://127.0.0.1:20081", trace: "retain-on-failure" },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: [
    {
      command: "node e2e/api.mjs",
      url: "http://127.0.0.1:20080/readyz",
      // The first run compiles the service.
      timeout: 900_000,
      reuseExistingServer: false,
      stdout: "pipe",
    },
    {
      command: "pnpm build && pnpm preview",
      url: "http://127.0.0.1:20081",
      reuseExistingServer: false,
    },
  ],
});
