import { expect, test } from "@playwright/test";

async function openScenario(page: import("@playwright/test").Page, board: string, example: string, sample: string) {
  await page.goto("/");
  await page.getByLabel("Board").selectOption(board);
  await page.getByRole("button", { name: /Scenarios/ }).click();
  await expect(page.locator(".monaco-editor")).toBeVisible();
  await page.getByLabel("Example").selectOption(example);
  await page.getByRole("button", { name: "Load firmware sample" }).click();
  await expect(page.getByText(`${sample}.elf`, { exact: false }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Run scenario" })).toBeEnabled();
}

async function replaceSource(page: import("@playwright/test").Page, source: string) {
  await page.locator(".monaco-editor .view-lines").click();
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.insertText(source);
}

test("Pico example, failure site, compile diagnostics, and Stop", async ({ page }) => {
  await openScenario(page, "pico", "s1_ready_press", "scenario-s1");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });

  await replaceSource(page, 'import type { Scenario } from "essiun-scenario";\nexport default async function (s: Scenario<"pico">) {\n  await s.wait(s.uart(0).line("never"), { within: "1ms" });\n}');
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Failed: WaitTimeout")).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: /scenario.ts:3:/ }).first().click();
  await expect(page.locator(".monaco-editor .line-numbers.active-line-number")).toHaveText("3");

  await replaceSource(page, "enum Broken { A }");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Compile error", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: /scenario.ts:1:/ }).first()).toBeVisible();

  await replaceSource(page, 'import type { Scenario } from "essiun-scenario";\nexport default async function (s: Scenario<"pico">) { await s.sleep("9s"); }');
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByRole("button", { name: "Stop scenario" })).toBeVisible();
  await page.getByRole("button", { name: "Stop scenario" }).click();
  await expect(page.getByText("Stopped", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Reset" })).toBeEnabled();
});

test("Arduino UNO example passes", async ({ page }) => {
  await openScenario(page, "arduino-uno", "uno_button_led", "scenario-uno");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
});
