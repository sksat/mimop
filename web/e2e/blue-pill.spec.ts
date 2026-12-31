import { chooseBoard, showTerminal, loadExample, uartText, showLine } from "./app";
import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";

test("Blue Pill drawing follows PC13 and NRST", async ({ page }) => {
  await page.goto("/component-test/board-blue-pill/");
  await page.getByRole("button", { name: "Toggle PC13" }).click();
  const led = page.locator(".blue-pill-led");
  await expect(led).toHaveAttribute("style", /drop-shadow/);
  await page.getByRole("button", { name: "RESET", exact: true }).click();
  await expect(led).not.toHaveAttribute("style", /drop-shadow/);
});

test.describe("Blue Pill blink", () => {
  test.skip(!existsSync("public/firmware/bluepill-blink.elf") && !process.env.CI, "Build samples with pnpm build:samples");

  test.beforeEach(async ({ page }) => {
    await page.goto("/?board=pico");
    await chooseBoard(page, "blue-pill");
    await loadExample(page, "bluepill-blink");
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await expect(page.locator('[data-board-art="blue-pill"]')).toBeVisible();
    await showTerminal(page);
    for (const port of [0, 1, 2]) {
      await expect(page.getByRole("button", { name: new RegExp(`^UART${port}`) })).toBeVisible();
    }
  });

  test("blinks and prints the banner again on NRST", async ({ page }) => {
    await page.getByRole("button", { name: "Run", exact: true }).click();
    const uart = uartText(page);
    await expect(uart).toHaveValue(/hello, blue pill/, { timeout: 15000 });
    const led = page.locator(".led-status-text");
    await expect(led).toContainText("PC13: ON", { timeout: 15000 });
    await expect(led).toContainText("PC13: OFF", { timeout: 15000 });
    await page.getByRole("button", { name: "RESET", exact: true }).click();
    await expect(uart).toHaveValue(/hello, blue pill\s+hello, blue pill/);
  });

  test("switches between three terminals at 390 px", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    // The narrow layout starts with the terminal closed, some time after the resize.
    await expect(page.locator("#ports")).toBeHidden();
    await showTerminal(page);
    for (const port of [0, 1, 2]) {
      await showLine(page, port);
      await expect(page.getByLabel(`Send to UART${port}`)).toBeVisible();
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  });
});
