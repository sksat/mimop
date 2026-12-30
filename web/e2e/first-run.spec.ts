import { boardButton, uartText } from "./app";
import { test, expect } from "@playwright/test";
import path from "path";
import { fileURLToPath } from "url";
import { readFile } from "fs/promises";
import { existsSync } from "node:fs";

const firmware = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../soc/rp2040/tests/firmware/blink_simple.elf",
);
const sampleManifest = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/firmware/manifest.json");

async function dropFirmware(page: import("@playwright/test").Page, name: string) {
  const bytes = await readFile(firmware);
  await page.evaluate(
    ({ data, name }) => {
      const file = new File([new Uint8Array(data)], name);
      const transfer = new DataTransfer();
      transfer.items.add(file);
      document.body.dispatchEvent(
        new DragEvent("dragenter", { bubbles: true, dataTransfer: transfer }),
      );
      document.body.dispatchEvent(
        new DragEvent("drop", { bubbles: true, dataTransfer: transfer }),
      );
    },
    { data: [...bytes], name },
  );
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => localStorage.removeItem("mimop:board"));
  await page.goto("/");
  await page.locator(".workbench:not([inert])").waitFor();
});

test("mobile toolbar, bounded board, and debug keyboard flow", async ({ page, isMobile }) => {
  test.skip(!isMobile);
  await page.getByRole("button", { name: "Change board" }).click();
  await expect(page.getByRole("listbox", { name: "Boards" })).toBeVisible();
  await page.keyboard.press("Escape");
  const toolbar = page.getByRole("group", { name: "Emulator controls" });
  const board = page.locator("[data-board-art]");
  const toolbarBox = await toolbar.boundingBox();
  const boardBox = await board.boundingBox();
  expect(toolbarBox).not.toBeNull();
  expect(boardBox).not.toBeNull();
  expect(toolbarBox!.y).toBeLessThan(boardBox!.y);
  expect((await toolbar.getByRole("button", { name: "Firmware" }).boundingBox())!.y).toBeLessThan(boardBox!.y);
  const state = await toolbar.getByRole("status", { name: "Emulator state" }).boundingBox();
  const readout = await page.locator(".timeline").boundingBox();
  const boardPicker = await boardButton(toolbar).boundingBox();
  expect(state!.y + state!.height).toBeLessThanOrEqual(readout!.y);
  expect(boardPicker!.y + boardPicker!.height).toBeLessThanOrEqual(state!.y);
  expect(readout!.y + readout!.height).toBeLessThanOrEqual(boardBox!.y);
  // Tall enough for readable pin names, short enough to leave the page scrollable around it.
  expect(boardBox!.height).toBeLessThanOrEqual(page.viewportSize()!.height * 2 / 3);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.getByLabel("Firmware file").setInputFiles(firmware);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
  const toggle = page.getByRole("button", { name: "CPU" });
  await toggle.click();
  await expect(page.getByRole("complementary", { name: "Debug snapshot" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Close debug drawer" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(toggle).toBeFocused();
});

test("first run and persistent invalid file error", async ({ page }) => {
  await expect(page.getByRole("heading", { name: /Run microcontroller/ })).toBeVisible();
  await expect(page.getByRole("button", { name: "Run Blink" })).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Choose file" }),
  ).toBeEnabled();
  await page.getByRole("button", { name: "Firmware", exact: true }).click();
  await expect(
    page.getByRole("group", { name: "Emulator controls" })
      .getByRole("button", { name: "Open file…" }),
  ).toBeEnabled();
  await page.getByLabel("Firmware file").setInputFiles(firmware);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Ready",
  );
  await expect(page.getByText("blink_simple.elf")).toBeVisible();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Running",
  );
  await page.getByRole("button", { name: "Pause" }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Paused",
  );
  await page.getByLabel("Firmware file").setInputFiles({
    name: "bad.elf",
    mimeType: "application/octet-stream",
    buffer: Buffer.from("garbage"),
  });
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Load failed",
  );
  await expect(page.getByRole("alert")).toContainText("bad.elf");
  await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
  await page.waitForTimeout(5500);
  await expect(page.getByRole("alert")).toContainText("bad.elf");
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Load failed");
  await expect(page.getByRole("alert")).toContainText("bad.elf");
  await page.getByLabel("Firmware file").setInputFiles(firmware);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("empty-state file button opens chooser from the keyboard", async ({ page }) => {
  // Subscribe before focusing: Playwright enables file-chooser interception
  // asynchronously when the listener is added, and a key press sent right
  // after it could open the picker before interception was on (no event,
  // although the app had clicked the enabled input with user activation).
  // Playwright offers no way to await that subscription; the awaited
  // focus() round-trips between it and the press are what order them, so
  // keep waitForEvent ahead of focus() rather than right before the press.
  const chooserPromise = page.waitForEvent("filechooser");
  const choose = page.getByRole("button", { name: "Choose file" });
  await expect(choose).toBeEnabled();
  await choose.focus();
  await page.keyboard.press("Enter");
  const chooser = await chooserPromise;
  await chooser.setFiles(firmware);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeFocused();
});

test("sample first run keeps focus and produces UART output", async ({ page }) => {
  test.skip(!existsSync(sampleManifest) && !process.env.CI, "Build samples with pnpm build:samples");
  expect(existsSync(sampleManifest)).toBe(true);
  await page.getByRole("button", { name: "Firmware", exact: true }).click();
  const sample = page.getByRole("button", { name: /Dual UART echo/ });
  await sample.click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  expect(await page.evaluate(() => document.activeElement?.tagName)).not.toBe("BODY");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  if (page.viewportSize()!.width < 900) await page.getByRole("button", { name: "Terminal" }).click();
  await expect(uartText(page))
    .toHaveValue(/port0 ready/, { timeout: 15000 });
  await page.getByRole("button", { name: "Pause" }).click();
  const reset = page.getByRole("button", { name: "Reset", exact: true });
  await reset.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  expect(await page.evaluate(() => document.activeElement?.tagName)).not.toBe("BODY");
});

test("loads a file dropped on the page", async ({ page }) => {
  await expect(
    page.getByRole("button", { name: "Choose file" }),
  ).toBeEnabled();
  await dropFirmware(page, "blink_simple.elf");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Ready",
  );
});

test("rejects a drop while running", async ({ page }) => {
  await expect(
    page.getByRole("button", { name: "Choose file" }),
  ).toBeEnabled();
  await page.getByLabel("Firmware file").setInputFiles(firmware);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Ready",
  );
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Running",
  );
  await dropFirmware(page, "replacement.elf");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText(
    "Running",
  );
  await expect(
    page.getByRole("status").filter({
      hasText: "Pause the emulator to load other firmware",
    }),
  ).toBeVisible();
  await expect(page.getByText("blink_simple.elf", { exact: true })).toBeVisible();
  await expect(page.getByText("replacement.elf", { exact: true })).toHaveCount(0);
});

test("the page and its worker share one download of the emulator", async ({ page }) => {
  const downloads: string[] = [];
  page.context().on("request", request => {
    // The dev server also answers `?import&url`, with a module that only holds the URL.
    if (/mimop_wasm_bg[^?]*\.wasm$/.test(request.url())) downloads.push(request.url());
  });
  await page.goto("/");
  await expect(page.getByText("No firmware").first()).toBeVisible();
  expect(downloads).toHaveLength(1);
});
