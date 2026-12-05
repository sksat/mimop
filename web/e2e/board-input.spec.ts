import { expect, test } from "@playwright/test";

async function loadSample(page: import("@playwright/test").Page, board: string, title: string) {
  await page.goto("/");
  await page.getByLabel("Board").selectOption(board);
  await page.getByRole("button", { name: new RegExp(title, "i") }).first().click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "Run", exact: true }).click();
}

test("Pico drive, recorded reset, and replay as scenario", async ({ page }) => {
  await loadSample(page, "pico", "s6|GPIO.*mirror");
  const gp3 = page.locator('.pico-board-labels [data-pin-label="GP3"]');
  await gp3.click();
  await expect(gp3).toHaveAttribute("aria-label", /driven high/);
  await expect(page.locator('.pico-board-labels [data-pin-label="GP4"]')).toHaveAttribute("data-gpio-active", "true");
  await page.getByText("Recorded inputs (1)").click();
  await expect(page.getByText("GP3 high")).toBeVisible();
  await page.getByRole("button", { name: "RUN (reset)" }).click();
  await expect(page.getByText("Recorded inputs (2)")).toBeVisible();
  await page.getByRole("button", { name: "Open as scenario" }).click();
  await expect(page.locator(".monaco-editor")).toBeVisible({ timeout: 15_000 });
  await expect(page.locator(".monaco-editor")).toContainText("s.gpio(3).set(true)");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
});

test("UNO D2 drive and keyboard Space", async ({ page }) => {
  await loadSample(page, "arduino-uno", "scenario.*uno|uno.*button");
  const d2 = page.locator('.uno-board-art [role="button"][aria-label^="D2:"]');
  await d2.click();
  await expect(d2).toHaveAttribute("aria-label", /driven high/);
  await expect(page.getByText(/D13 LED ON/)).toBeVisible();
  await d2.focus();
  await page.keyboard.press("Space");
  await expect(d2).toHaveAttribute("aria-label", /driven low/);
});
