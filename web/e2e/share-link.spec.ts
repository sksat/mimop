import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const firmwareDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/firmware");
const manifestPath = path.join(firmwareDir, "manifest.json");
const available = existsSync(manifestPath);
test.skip(!available && !process.env.CI, "Build samples with pnpm build:samples to run this spec");
interface SampleEntry { id: string; boards: string[]; title: string; file: string; size: number }
const samples: SampleEntry[] = available ? (JSON.parse(await readFile(manifestPath, "utf8")).samples as SampleEntry[]) : [];
const sample = samples[0];

if (sample) {
  test("opens a sample link without running", async ({ page }) => {
    await page.goto(`/#v=1&board=${sample.boards[0]}&sample=${sample.id}&speed=0.5`);
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue(sample.boards[0]);
    await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
    await expect(page.getByRole("button", { name: "Pause" })).toHaveCount(0);
    await expect(page.getByRole("status").filter({ hasText: "Opened from a shared link" })).toBeVisible();
    await expect(page.getByLabel("Speed")).toHaveValue("0.5");
  });

  test("shares a bundled sample round trip", async ({ page, context }) => {
    await page.goto("/");
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
    await page.getByRole("combobox", { name: "Board" }).selectOption(sample.boards[0]);
    await page.getByRole("button", { name: new RegExp(sample.title) }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await page.getByRole("button", { name: "Share" }).click();
    const url = await page.evaluate(() => navigator.clipboard.readText());
    const opened = await context.newPage();
    await opened.goto(url);
    await expect(opened.locator(".elf-file-name")).toHaveText(sample.file);
    await expect(opened.getByRole("button", { name: "Run" })).toBeEnabled();
  });

  test("shares an embedded ELF round trip", async ({ page, context }) => {
    await page.goto("/");
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
    await page.getByRole("combobox", { name: "Board" }).selectOption(sample.boards[0]);
    await page.getByLabel("Firmware file").setInputFiles(path.join(firmwareDir, sample.file));
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await page.getByRole("button", { name: "Share" }).click();
    const url = await page.evaluate(() => navigator.clipboard.readText());
    const opened = await context.newPage();
    await opened.goto(url);
    await expect(opened.locator(".elf-file-name")).toHaveText(sample.file);
    await expect(opened.getByRole("button", { name: "Run" })).toBeEnabled();
  });
}

test("invalid shared board leaves empty state usable", async ({ page }) => {
  await page.goto("/#v=1&board=nope");
  await expect(page.getByRole("alert")).toContainText("Unknown board");
  await expect(page.getByText("Load firmware to start")).toBeVisible();
});
