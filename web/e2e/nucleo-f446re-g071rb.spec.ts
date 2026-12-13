import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";

for (const [board, sample, banner, led] of [
  ["nucleo-f446re", "f446-blink", /Hello, Nucleo!/, "LD2"],
  ["nucleo-g071rb", "g071-blink", /Hello from G071/, "LD4"],
] as const) {
  test.describe(board, () => {
    test.skip(!existsSync(`public/firmware/${sample}.elf`) && !process.env.CI, "Build samples with pnpm build:samples");

    test.beforeEach(async ({ page }) => {
      await page.goto("/");
      await page.getByRole("combobox", { name: "Board" }).selectOption(board);
      await page.getByRole("combobox", { name: "Try a sample" }).selectOption(sample);
      await page.getByRole("button", { name: "Load sample" }).click();
      await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
      await expect(page.locator(`[data-board-art="${board}"]`)).toBeVisible();
      await expect(page.getByRole("button", { name: "B1 (user button)" })).toBeVisible();
      await expect(page.locator(".led-status-text")).toContainText(led);
    });

    test("prints the UART banner and blinks", async ({ page }) => {
      await page.getByRole("button", { name: "Run", exact: true }).click();
      await expect(page.getByRole("textbox", { name: "UART0 Output (output)" })).toHaveValue(banner, { timeout: 15000 });
      const status = page.locator(".led-status-text");
      await expect(status).toContainText(/\bON\b/, { timeout: 15000 });
      await expect(status).toContainText(/\bOFF\b/, { timeout: 15000 });
    });

    test.describe("mobile", () => {
      test.use({ viewport: { width: 390, height: 844 } });
      test("fits a 390px viewport", async ({ page }) => {
        await expect(page.locator(".led-status-text")).toBeVisible();
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
      });
    });
  });
}
