import path from "node:path";
import { defineConfig } from "@playwright/test";

const reportRoot = process.env.E2E_REPORT_DIR
  ? path.resolve(process.env.E2E_REPORT_DIR)
  : path.resolve(__dirname, "../../../.test-results/e2e-web-latest");

const browserChannel =
  process.env.E2E_BROWSER_CHANNEL !== undefined
    ? process.env.E2E_BROWSER_CHANNEL
    : "chrome";

export default defineConfig({
  testDir: "./tests",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 90_000,
  expect: {
    timeout: 20_000,
  },
  outputDir: path.join(reportRoot, "test-results"),
  reporter: [
    ["list"],
    [
      "html",
      { outputFolder: path.join(reportRoot, "web-report/html"), open: "never" },
    ],
    [
      "junit",
      { outputFile: path.join(reportRoot, "web-report/junit.xml") },
    ],
  ],
  use: {
    baseURL: process.env.E2E_BASE_URL || "http://127.0.0.1:8080",
    headless: true,
    ...(browserChannel ? { channel: browserChannel } : {}),
    screenshot: "only-on-failure",
    trace: "retain-on-failure",
    viewport: { width: 1440, height: 900 },
  },
});
