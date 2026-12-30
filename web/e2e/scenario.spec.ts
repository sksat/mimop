import { chooseBoard, shareMenu } from "./app";
import { expect, test } from "@playwright/test";
import { expectMonaco } from "./monaco";

async function openScenario(page: import("@playwright/test").Page, board: string, example: string, sample: string) {
  await page.goto("/?board=pico");
  await chooseBoard(page, board);
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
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

  await replaceSource(page, 'import type { Scenario } from "mimop-scenario";\nexport default async function (s: Scenario<"pico">) {\n  await s.wait(s.uart(0).line("never"), { within: "1ms" });\n}');
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Failed: WaitTimeout")).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: /scenario.ts:3:/ }).first().click();
  await expect(page.locator(".monaco-editor .line-numbers.active-line-number")).toHaveText("3");

  await replaceSource(page, "enum Broken { A }");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Compile error", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: /scenario.ts:1:/ }).first()).toBeVisible();

  await replaceSource(page, 'import type { Scenario } from "mimop-scenario";\nexport default async function (s: Scenario<"pico">) { await s.sleep("9s"); }');
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByRole("button", { name: "Stop scenario" })).toBeVisible();
  await page.getByRole("button", { name: "Close scenario" }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toContainText(/scenario/i);
  await page.getByRole("button", { name: "Stop scenario" }).click();
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expect(page.getByText("Stopped", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Reset", exact: true })).toBeEnabled();
});

test("Arduino UNO example passes", async ({ page }) => {
  await openScenario(page, "arduino-uno", "uno_button_led", "scenario-uno");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
});

test("Nucleo interrupt example passes", async ({ page }) => {
  await openScenario(page, "nucleo-f411re", "nucleo_irq_echo_b1", "nucleo-uart-irq");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
});

test("recursive script failure leaves Pico controls usable", async ({ page }) => {
  await openScenario(page, "pico", "s1_ready_press", "scenario-s1");
  await replaceSource(page, "export default async function(s) { function f(n){ return f(n+1)+1; } f(0); }");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Failed: ScriptError" })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".scenario-report")).toContainText("Maximum call stack size exceeded");
  await page.getByRole("button", { name: "Reset", exact: true }).click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByRole("button", { name: "Pause" })).toBeEnabled();
});

test("scenario report and share controls fit a 390px viewport", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openScenario(page, "pico", "s1_ready_press", "scenario-s1");
  await replaceSource(page, 'export default async function(s) { s.log("a long report entry ".repeat(30)); s.spawn(async () => { await s.wait(s.uart(0).line("pending")); }); await s.wait(s.uart(0).line("never"), { within: "1ms" }); }');
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Failed: WaitTimeout" })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".scenario-report")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Log" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Pending waits" })).toBeVisible();
  await shareMenu(page);
  await expect(page.getByRole("checkbox", { name: "Include scenario" })).toBeVisible();
  for (const selector of ["#scenario-seed", "#scenario-limit", ".scenario-report"]) {
    const box = await page.locator(selector).boundingBox();
    expect(box).not.toBeNull();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(390);
  }
  const run = await page.getByRole("button", { name: "Run scenario" }).boundingBox();
  expect(run).not.toBeNull();
  expect(run!.x + run!.width).toBeLessThanOrEqual(390);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
});

test("a correct scenario shows no error in the editor", async ({ page }) => {
  await page.goto("/?board=pico");
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  const example = page.getByLabel("Example");
  await expect(example.locator("option")).not.toHaveCount(1);
  await example.selectOption({ index: 1 });
  await expect(page.locator(".monaco-editor .view-lines")).toContainText("mimop-scenario");
  // The type checker must report before its silence means anything.
  await page.locator(".monaco-editor .view-lines").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type("\nconst mistake: number = 'text';\n");
  await expect(page.locator(".monaco-editor .squiggly-error")).toHaveCount(1, { timeout: 15_000 });
});

test("typing after a board change edits that board's draft", async ({ page }) => {
  await page.goto("/?board=pico");
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await chooseBoard(page, "pico2");
  await expect(page).toHaveURL(/board=pico2/);
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await page.locator(".monaco-editor .view-lines").click();
  await page.keyboard.type("// for pico2");
  await expect(page.locator(".monaco-editor .view-lines")).toContainText("for pico2");
  await expect.poll(() => page.evaluate(() => Object.entries(localStorage).filter(([, v]) => v.includes("for pico2")).map(([k]) => k)))
    .toEqual([expect.stringMatching(/pico2$/)]);
});

test("colours the source and follows the page theme", async ({ page }) => {
  await page.goto("/?board=pico");
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await page.getByLabel("Example").selectOption("s1_ready_press");
  const colours = () => page.locator(".monaco-editor .view-line span span").evaluateAll((spans) =>
    new Set(spans.map((span) => getComputedStyle(span).color)).size);
  const background = () => page.locator(".monaco-editor .monaco-editor-background").first()
    .evaluate((node) => getComputedStyle(node).backgroundColor);
  await expect.poll(colours).toBeGreaterThan(4);
  await page.getByRole("button", { name: "Light", exact: true }).click();
  await expect.poll(background).toBe("rgb(255, 255, 254)");
  await page.getByRole("button", { name: "Dark", exact: true }).click();
  await expect.poll(background).toBe("rgb(30, 30, 30)");
  await expect.poll(colours).toBeGreaterThan(4);
});

test("offers a reload when the editor cannot be fetched", async ({ page }) => {
  await page.route(/monacoEditor/, (route) => route.fulfill({ status: 404 }));
  await page.goto("/?board=pico");
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expect(page.getByText("The code editor could not be loaded.")).toBeVisible();
  await page.getByRole("textbox", { name: "Scenario source" }).fill("// kept");
  await page.unroute(/monacoEditor/);
  await page.getByRole("button", { name: "Reload page" }).click();
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await expect(page.locator(".monaco-editor .view-lines")).toContainText("// kept");
});

test("the editor fills the tool and follows its drag handle", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/?board=pico");
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  const height = async () => (await page.locator(".monaco-editor").first().boundingBox())!.height;
  await expect.poll(height).toBeGreaterThan(380);
  const before = await height();
  const handle = (await page.getByRole("separator", { name: "Tool height" }).boundingBox())!;
  const x = handle.x + handle.width / 2;
  const y = handle.y + handle.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, y - 100, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => Math.abs(before - 100 - await height())).toBeLessThan(5);
  const smaller = await height();
  await page.reload();
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await expect.poll(async () => Math.abs(smaller - await height())).toBeLessThan(3);
});
