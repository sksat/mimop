import { firmwareMenu, loadExample } from "./app";
import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import { deflateRawSync } from "node:zlib";

const firmwareDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/firmware");
const manifestPath = path.join(firmwareDir, "manifest.json");
const manifest = existsSync(manifestPath) ? JSON.parse(await readFile(manifestPath, "utf8")) as { samples: Array<{ id: string; boards: string[] }> } : null;
const sample = manifest?.samples.find((entry) => entry.id === "rp2040-blink" && entry.boards.includes("pico"));
const sampleAvailable = !!sample && existsSync(path.join(firmwareDir, "rp2040-blink.elf"));

function syntheticRom() {
  const buffer = Buffer.alloc(16384);
  buffer.writeUInt32LE(0x20042000, 0);
  buffer.writeUInt32LE(0x00000101, 4);
  buffer.set([0x4d, 0x75, 1, 3], 0x10);
  buffer.set([0xfe, 0xe7], 0x100);
  return { name: "synthetic-rp2040.bin", mimeType: "application/octet-stream", buffer };
}

function flashElf() {
  // Mirror flash_elf() in web/bindings/src/bridge.rs.
  const buffer = Buffer.alloc(84 + 256);
  buffer.set([0x7f, 0x45, 0x4c, 0x46, 1, 1, 1], 0);
  buffer.writeUInt16LE(2, 16); // ET_EXEC
  buffer.writeUInt16LE(40, 18); // ARM
  buffer.writeUInt32LE(1, 20);
  buffer.writeUInt32LE(0x10000001, 24);
  buffer.writeUInt32LE(52, 28);
  buffer.writeUInt16LE(52, 40);
  buffer.writeUInt16LE(32, 42);
  buffer.writeUInt16LE(1, 44);
  buffer.writeUInt16LE(40, 46);
  buffer.writeUInt32LE(1, 52); // PT_LOAD
  buffer.writeUInt32LE(84, 56);
  buffer.writeUInt32LE(0x10000000, 60);
  buffer.writeUInt32LE(0x10000000, 64);
  buffer.writeUInt32LE(256, 68);
  buffer.writeUInt32LE(256, 72);
  buffer.writeUInt32LE(5, 76); // R+X
  buffer.writeUInt32LE(4, 80);
  buffer.writeUInt32LE(0x20040000, 84);
  buffer.writeUInt32LE(0x10000009, 88);
  return { name: "flash.elf", mimeType: "application/octet-stream", buffer };
}

function unmodelledMmioElf() {
  const elf = flashElf();
  const buffer = elf.buffer;
  buffer.writeUInt32LE(0x20000009, 24);
  buffer.writeUInt32LE(0x20000000, 60);
  buffer.writeUInt32LE(0x20000000, 64);
  buffer.writeUInt32LE(0x20000009, 88);
  buffer.writeUInt16LE(0x4901, 92);
  buffer.writeUInt16LE(0x6008, 94);
  buffer.writeUInt16LE(0xe7fe, 96);
  buffer.writeUInt32LE(0x4006c000, 100);
  return { ...elf, name: "mmio.elf" };
}

test("lenient MMIO records the first unmodelled register access", async ({ page }) => {
  await page.goto("/?board=pico");
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await page.getByRole("group", { name: "Emulator controls" }).getByLabel("Firmware file").setInputFiles(unmodelledMmioElf());
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByText("Boot & MMIO", { exact: true }).click();
  await page.getByRole("combobox", { name: "MMIO policy" }).selectOption("lenient");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await page.keyboard.press("Escape");
  for (let i = 0; i < 3; i++) await page.getByRole("button", { name: "Step", exact: true }).click();
  await page.getByRole("button", { name: "Settings" }).click();
  const warnings = page.getByText(/MMIO warnings \([1-9]\d*\)/);
  await expect(warnings).toBeVisible();
  await warnings.click();
  await expect(page.getByText(/4006c000/i)).toBeVisible();
});

test("a matching synthetic ROM opens a v3 firmware link", async ({ page }) => {
  const rom = syntheticRom();
  const sha = createHash("sha256").update(rom.buffer).digest("hex");
  const elf = flashElf();
  const encoded = deflateRawSync(elf.buffer).toString("base64url");
  await page.goto(`/#v=3&board=pico&boot=rom&rom=${sha}&elf=${encoded}&name=flash.elf&speed=unlimited`);
  await expect(page.getByRole("status").filter({ hasText: "This link requires boot ROM" })).toBeVisible();
  await page.getByLabel("Link boot ROM file").setInputFiles(rom);
  await expect(page.getByRole("status").filter({ hasText: "This link requires boot ROM" })).toHaveCount(0);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(page.getByText("ROM boot (B2)")).toBeVisible();
});

test("lenient MMIO reloads a sample and displays its live badge", async ({ page }) => {
  test.skip(!sampleAvailable, "Build the rp2040-blink sample to run this spec");
  await page.goto("/?board=pico");
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await loadExample(page, sample!.id);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByText("Boot & MMIO", { exact: true }).click();
  await page.getByRole("combobox", { name: "MMIO policy" }).selectOption("lenient");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(page.getByText("lenient MMIO", { exact: true })).toBeVisible();
  await expect(page.locator(".tick-display .tick-value").first()).toHaveText("0");
});

test("a RAM-only ELF under ROM boot explains how to load it", async ({ page }) => {
  test.skip(!sampleAvailable, "Build the rp2040-blink sample to run this spec");
  await page.goto("/?board=pico");
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByText("Boot & MMIO", { exact: true }).click();
  await page.getByLabel("Boot ROM file").setInputFiles(syntheticRom());
  await expect(page.getByText(/Unknown ROM/)).toBeVisible();
  await page.keyboard.press("Escape");
  await loadExample(page, sample!.id);
  await expect(page.getByRole("alert").filter({ hasText: "rp2040-blink" })).toContainText("switch Boot mode to Direct ELF");
});

test("v3 MMIO link applies settings without starting firmware", async ({ page }) => {
  await page.goto("/#v=3&board=pico&mmio=lenient&speed=unlimited");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByText("Boot & MMIO", { exact: true }).click();
  await expect(page.getByRole("combobox", { name: "MMIO policy" })).toHaveValue("lenient");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("No firmware");
});

test("v3 ROM link waits for a matching ROM or direct choice", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/#v=3&board=pico&boot=rom&rom=${"a".repeat(64)}&speed=unlimited`);
  await expect(page.getByRole("status").filter({ hasText: "This link requires boot ROM" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await page.getByRole("button", { name: "Boot direct instead" }).click();
  await expect(page.getByRole("status").filter({ hasText: "This link requires boot ROM" })).toHaveCount(0);
});

test("a user supplied RP2040 ROM is identified and applied", async ({ page }) => {
  test.skip(!process.env.MIMOP_RP2040_BOOTROM, "Set MIMOP_RP2040_BOOTROM to run this spec");
  await page.goto("/?board=pico");
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByText("Boot & MMIO", { exact: true }).click();
  await page.getByLabel("Boot ROM file").setInputFiles(process.env.MIMOP_RP2040_BOOTROM!);
  await expect(page.getByText(/SHA-256 [0-9a-f]{12}/)).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Boot mode" })).toHaveValue("rom");
});

test("synthetic RP2040 ROM reloads firmware and gates saved state restore", async ({ page, browser }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const rom = syntheticRom();
  const prefix = createHash("sha256").update(rom.buffer).digest("hex").slice(0, 12);
  await page.goto("/?board=pico");
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByText("Boot & MMIO", { exact: true }).click();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await page.getByLabel("Boot ROM file").setInputFiles(rom);
  await expect(page.getByText(/Unknown ROM/)).toBeVisible();
  await expect(page.getByText(`SHA-256 ${prefix}`, { exact: false })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("group", { name: "Emulator controls" }).getByLabel("Firmware file").setInputFiles(flashElf());
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(page.locator(".tick-display .tick-value").first()).toHaveText("0");
  await expect(page.getByText("ROM boot (B2)")).toBeVisible();
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("combobox", { name: "Boot mode" }).selectOption("direct");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(page.getByText("ROM boot (B2)")).toHaveCount(0);
  await page.getByLabel("Boot ROM file").setInputFiles(rom);
  await expect(page.getByText("ROM boot (B2)")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Step", exact: true }).click();
  const tickDisplay = page.locator(".tick-display .tick-value").first();
  await expect(tickDisplay).not.toHaveText("0");
  const tick = (await tickDisplay.textContent())?.trim();
  const downloadPromise = page.waitForEvent("download");
  await firmwareMenu(page);
  await page.getByRole("button", { name: "Save state" }).click();
  const download = await downloadPromise;
  const stateFile = await download.path();
  expect(stateFile).not.toBeNull();

  const other = await browser.newContext();
  try {
    const opened = await other.newPage();
    await opened.goto("/?board=pico");
    await opened.getByRole("combobox", { name: "Board" }).selectOption("pico");
    await firmwareMenu(opened);
    await opened.getByLabel("State file").setInputFiles(stateFile!);
    await expect(opened.getByRole("alert")).toContainText("saved with boot ROM");
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText("0");
    await opened.getByLabel("Required boot ROM file").setInputFiles(rom);
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText(tick!);
    await expect(opened.getByRole("alert")).toHaveCount(0);
  } finally { await other.close(); }
});
