import { defineConfig } from "@playwright/test";

const E2E_PORT = Number(process.env.MIMOP_E2E_PORT ?? 5199);

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  use: {
    baseURL: `http://localhost:${E2E_PORT}`,
    headless: true,
    // Actions, console and network only: page captures make the run half as long again.
    trace: { mode: "retain-on-failure", screenshots: false, snapshots: false, sources: false },
  },
  webServer: {
    command: `npx vite --port ${E2E_PORT} --strictPort`,
    url: `http://localhost:${E2E_PORT}`,
    reuseExistingServer: true,
  },
  projects: [
    {
      name: "chromium",
      use: { browserName: "chromium" },
    },
    {
      name: "mobile",
      testMatch: "**/first-run.spec.ts",
      use: { browserName: "chromium", viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true },
    },
  ],
});
