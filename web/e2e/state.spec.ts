import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const firmwareDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/firmware");
const manifestPath = path.join(firmwareDir, "manifest.json");
const manifest = existsSync(manifestPath) ? JSON.parse(await readFile(manifestPath, "utf8")) as { samples: Array<{ id: string; boards: string[] }> } : null;
const sample = manifest?.samples.find((entry) => entry.id === "rp2040-uart-echo" && entry.boards.includes("pico"));
test.skip(!sample || !existsSync(path.join(firmwareDir, "rp2040-uart-echo.elf")), "Build the rp2040-uart-echo sample to run saved state tests");

async function pauseWithState(page: import("@playwright/test").Page) {
  await page.goto("/");
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await page.getByRole("combobox", { name: "Try a sample" }).selectOption(sample!.id);
  await page.getByRole("button", { name: "Load sample" }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByLabel("UART0 Output (output)")).toHaveValue(/port0 ready/i);
  await page.getByRole("button", { name: "Pause" }).click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeVisible();
  return (await page.locator(".tick-display .tick-value").first().textContent())!.trim();
}

test("shared state resumes at the saved tick with sample firmware", async ({ page, context, browser }) => {
  const tick = await pauseWithState(page);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
  await page.getByRole("checkbox", { name: "Include current state" }).check();
  await page.getByRole("button", { name: "Share", exact: true }).click();
  // Saving and compressing the state is asynchronous, unlike a plain link.
  await expect(page.getByRole("status", { name: "Share status" })).toContainText("Link copied");
  const url = await page.evaluate(() => navigator.clipboard.readText());
  expect(url).toContain("#v=2&");
  const other = await browser.newContext();
  try {
    const opened = await other.newPage();
    await opened.goto(url);
    await expect(opened.getByRole("status").filter({ hasText: "saved state at tick" })).toBeVisible();
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText(tick);
    await expect(opened.getByLabel("UART0 Output (output)")).toHaveValue("");
    await expect(opened.getByRole("button", { name: "Reset", exact: true })).toHaveAttribute("aria-disabled", "false");
    await opened.getByRole("button", { name: "Run", exact: true }).click();
    await expect.poll(async () => (await opened.locator(".tick-display .tick-value").first().textContent())?.trim()).not.toBe(tick);
    // The attached sample is what Reset reloads.
    await opened.getByRole("button", { name: "Reset", exact: true }).click();
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText("0");
  } finally { await other.close(); }
});

test("state file restores after reload and rejects a different board", async ({ page }) => {
  const tick = await pauseWithState(page);
  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "Save state" }).click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toMatch(/^pico-tick\d+\.state$/);
  const file = await download.path();
  expect(file).not.toBeNull();
  await page.reload();
  await expect(page.getByRole("button", { name: "Load state" })).toBeEnabled();
  await page.getByLabel("State file").setInputFiles(file!);
  await expect(page.locator(".tick-display .tick-value").first()).toHaveText(tick);
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico2");
  await expect(page.getByRole("button", { name: "Load state" })).toBeEnabled();
  await page.getByLabel("State file").setInputFiles(file!);
  await expect(page.getByRole("alert")).toContainText("This state was saved on Raspberry Pi Pico");
  await expect(page.getByRole("alert")).toContainText("Raspberry Pi Pico 2");
});
