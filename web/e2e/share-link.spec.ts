import { firmwareMenu, shareMenu } from "./app";
import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expectMonaco } from "./monaco";

const firmwareDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/firmware");
const manifestPath = path.join(firmwareDir, "manifest.json");
const available = existsSync(manifestPath);
test.skip(!available && !process.env.CI, "Build samples with pnpm build:samples to run this spec");
interface SampleEntry { id: string; boards: string[]; title: string; file: string; size: number }
const samples: SampleEntry[] = available ? (JSON.parse(await readFile(manifestPath, "utf8")).samples as SampleEntry[]) : [];
const firstSample = samples.find((entry) => !entry.boards.includes("pico") && entry.boards.some((board) => board !== "pico"));
const firstBoard = firstSample?.boards.find((entry) => entry !== "pico");

for (const [board, id] of [
  [firstBoard, firstSample?.id],
  ["nucleo-f446re", "f446-blink"],
  ["nucleo-l476rg", "l476-hello"],
  ["nucleo-g071rb", "g071-blink"],
  ["nucleo-h743zi2", "h743-blink"],
  ["nucleo-h753zi", "h743-blink"],
  ["blue-pill", "bluepill-blink"],
] as const) {
  if (!board || !id) continue;
  const hasBoardArt = board.startsWith("nucleo-") || board === "blue-pill";
  const checkSpeedAndEmbeddedElf = id === firstSample?.id;
  const sample = samples.find((entry) => entry.id === id);
  test.describe(board, () => {
    test.skip((!sample || !existsSync(path.join(firmwareDir, sample.file))) && !process.env.CI, "Build samples with pnpm build:samples");
    test("opens a sample link without running", async ({ page }) => {
      await page.goto(`/#v=1&board=${board}&sample=${id}${checkSpeedAndEmbeddedElf ? "&speed=0.5" : ""}`);
      if (hasBoardArt) await expect(page.locator(`[data-board-art="${board}"]`)).toBeVisible();
      await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue(board);
      await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
      await expect(page.getByRole("button", { name: "Pause" })).toHaveCount(0);
      await expect(page.getByRole("status").filter({ hasText: "Opened from a shared link" })).toBeVisible();
      if (checkSpeedAndEmbeddedElf) await expect(page.getByRole("combobox", { name: /^Speed/ })).toHaveValue("0.5");
    });

    for (const source of ["bundled sample", "embedded ELF"] as const) {
      if (!checkSpeedAndEmbeddedElf && source === "embedded ELF") continue;
      test(`shares a ${source} round trip`, async ({ page, context, browser }) => {
        if (!sample) throw Error(`Missing sample ${id}`);
        await page.goto("/?board=pico");
        await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
        await page.getByRole("combobox", { name: "Board" }).selectOption(board);
        if (source === "bundled sample") {
          await firmwareMenu(page);
          await page.getByRole("button", { name: new RegExp(sample.title) }).click();
        } else {
          await expect(page.getByLabel("Firmware file")).toBeEnabled();
          await page.getByLabel("Firmware file").setInputFiles(path.join(firmwareDir, sample.file));
        }
        await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
        await page.getByRole("combobox", { name: /^Speed/ }).selectOption("0.5");
        await shareMenu(page);
        await page.getByRole("button", { name: "Copy link", exact: true }).click();
        const url = await page.evaluate(() => navigator.clipboard.readText());
        const ctx = await browser.newContext();
        try {
          const opened = await ctx.newPage();
          await opened.goto(url);
          await expect(opened.getByRole("combobox", { name: "Board" })).toHaveValue(board);
          if (hasBoardArt) await expect(opened.locator(`[data-board-art="${board}"]`)).toBeVisible();
          await expect(opened.getByRole("combobox", { name: /^Speed/ })).toHaveValue("0.5");
          await expect(opened.locator(".elf-file-name")).toHaveText(sample.file);
          await expect(opened.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
          await expect(opened.getByRole("button", { name: "Pause" })).toHaveCount(0);
        } finally {
          await ctx.close();
        }
      });
    }
  });
}

test("a shared link notice clears on Run without covering or moving the board", async ({ page }) => {
  await page.goto("/#v=1&board=pico&sample=rp2040-blink");
  const notice = page.getByText(/Opened from a shared link/);
  await expect(notice).toBeVisible();
  const board = page.locator("[data-board-art]");
  const before = await board.boundingBox();
  const box = await page.locator(".notices .notice").boundingBox();
  expect(box!.y + box!.height).toBeLessThanOrEqual(before!.y);
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(notice).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Pause" })).toBeVisible();
  expect(await board.boundingBox()).toEqual(before);
});

test("invalid shared board leaves empty state usable", async ({ page }) => {
  await page.goto("/#v=1&board=nope");
  await expect(page.getByRole("alert")).toContainText("Unknown board");
  await firmwareMenu(page);
  await expect(page.getByRole("button", { name: "Open ELF…" })).toBeEnabled();
});

test("shares a scenario without starting it on open", async ({ page, context, browser }) => {
  test.skip(!available && !process.env.CI, "Build samples to run this spec");
  const source = 'export default async function (s) { await s.sleep("1ms"); }';
  await page.goto("/?board=pico");
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await page.getByLabel("Example").selectOption("s1_ready_press");
  await page.getByRole("button", { name: "Load firmware sample" }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await page.locator(".monaco-editor .view-lines").click();
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.insertText(source);
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(source);
  await shareMenu(page);
  await expect(page.getByRole("checkbox", { name: "Include scenario" })).toBeChecked();
  await shareMenu(page);
  await page.getByRole("button", { name: "Copy link", exact: true }).click();
  const url = await page.evaluate(() => navigator.clipboard.readText());
  const openedContext = await browser.newContext();
  try {
    const opened = await openedContext.newPage();
    await opened.goto(url);
    await expect(opened.getByRole("status").filter({ hasText: "Opened from a shared link" })).toBeVisible();
    await expectMonaco(opened);
    await expect(opened.locator(".monaco-editor .view-lines")).toContainText(source);
    await expect(opened.locator(".scenario-result strong")).toHaveText("Idle");
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText("0");
    await opened.waitForTimeout(500);
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText("0");
    await opened.getByRole("button", { name: "Run scenario" }).click();
    await expect(opened.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
  } finally {
    await openedContext.close();
  }
});

test("share notice fits a narrow viewport and returns focus on dismissal", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: {
      writeText: () => Promise.reject(new Error("denied")),
    } });
  });
  await page.goto("/?board=pico");
  await shareMenu(page);
  await page.getByRole("button", { name: "Copy link", exact: true }).click();
  await expect(page.getByRole("status", { name: "Share status" })).toContainText("Copy failed");
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await page.getByRole("button", { name: "Dismiss share notice" }).click();
  await expect(page.getByRole("button", { name: "Copy link", exact: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Share", exact: true })).toBeFocused();
});
