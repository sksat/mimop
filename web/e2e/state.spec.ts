import { chooseBoard, openFile, boardButton, shareMenu } from "./app";
import { loadExample, run, pause, reset, uartText } from "./app";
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
  await page.goto("/?board=pico");
  await chooseBoard(page, "pico");
  await loadExample(page, sample!.id);
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await run(page);
  await expect(uartText(page)).toHaveValue(/port0 ready/i);
  await pause(page);
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeVisible();
  return (await page.locator(".tick-display .tick-value").first().textContent())!.trim();
}

test("shared state resumes at the saved tick with sample firmware", async ({ page, context, browser }) => {
  const tick = await pauseWithState(page);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
  await shareMenu(page);
  await page.getByRole("checkbox", { name: "Include snapshot" }).check();
  await shareMenu(page);
  await page.getByRole("button", { name: "Copy link", exact: true }).click();
  // Saving and compressing the state is asynchronous, unlike a plain link.
  await expect(page.getByRole("status", { name: "Share status" })).toContainText("Link copied");
  const url = await page.evaluate(() => navigator.clipboard.readText());
  expect(url).toContain("#v=2&");
  const other = await browser.newContext();
  try {
    const opened = await other.newPage();
    await opened.goto(url);
    await expect(opened.getByRole("status").filter({ hasText: "snapshot at tick" })).toBeVisible();
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText(tick);
    await expect(uartText(opened)).toHaveValue("");
    await expect(opened.getByRole("button", { name: "Reset", exact: true })).toHaveAttribute("aria-disabled", "false");
    await run(opened);
    await expect.poll(async () => (await opened.locator(".tick-display .tick-value").first().textContent())?.trim()).not.toBe(tick);
    // The attached sample is what Reset reloads.
    await reset(opened);
    await expect(opened.locator(".tick-display .tick-value").first()).toHaveText("0");
  } finally { await other.close(); }
});

test("snapshot restores after reload and switches boards on drop", async ({ page }) => {
  const tick = await pauseWithState(page);
  const downloadPromise = page.waitForEvent("download");
  await shareMenu(page);
  await page.getByRole("button", { name: "Save snapshot" }).click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toMatch(/^pico-tick\d+\.state$/);
  const file = await download.path();
  expect(file).not.toBeNull();
  await page.reload();
  await openFile(page, file!);
  await expect(page.locator(".tick-display .tick-value").first()).toHaveText(tick);
  await chooseBoard(page, "pico2");
  await expect(boardButton(page)).toHaveAccessibleName(/Raspberry Pi Pico 2/);
  await expect(page.getByLabel("Firmware file")).toBeEnabled();
  await page.evaluate(bytes => {
    const transfer = new DataTransfer();
    transfer.items.add(new File([new Uint8Array(bytes)], "renamed.bin"));
    window.dispatchEvent(new DragEvent("drop", { dataTransfer: transfer }));
  }, Array.from(await readFile(file!)));
  await expect(boardButton(page)).toHaveAccessibleName(/Raspberry Pi Pico$/);
  await expect(page.locator(".tick-display .tick-value").first()).toHaveText(tick);
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("v2 state link resumes deterministically through the worker", async ({ page, context, browser }) => {
  const steps = 40;
  await pauseWithState(page);
  const tickDisplay = (p: import("@playwright/test").Page) => p.locator(".tick-display .tick-value").first();
  const ledStatus = (p: import("@playwright/test").Page) => p.locator(".led-status-text").first();
  async function advance(p: import("@playwright/test").Page) {
    for (let index = 0; index < steps; index++) {
      const before = (await tickDisplay(p).textContent())?.trim();
      await p.getByRole("button", { name: "Step", exact: true }).click();
      await expect(tickDisplay(p)).not.toHaveText(before!);
    }
  }
  async function savedBytes(p: import("@playwright/test").Page) {
    const downloadPromise = p.waitForEvent("download");
    await shareMenu(p);
    await p.getByRole("button", { name: "Save snapshot" }).click();
    const download = await downloadPromise;
    return readFile(await download.path());
  }

  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
  await shareMenu(page);
  await page.getByRole("checkbox", { name: "Include snapshot" }).check();
  await shareMenu(page);
  await page.getByRole("button", { name: "Copy link", exact: true }).click();
  await expect(page.getByRole("status", { name: "Share status" })).toContainText("Link copied");
  const url = await page.evaluate(() => navigator.clipboard.readText());
  const stLength = new URL(url).hash.slice(1).split("&").find((part) => part.startsWith("st="))?.slice(3).length;
  expect(stLength).toBeDefined();
  test.info().annotations.push({ type: "st-length", description: String(stLength) });
  expect(stLength!).toBeLessThan(40 * 1024);

  const initialUart = await uartText(page).inputValue();
  await advance(page);
  const expected = {
    tick: (await tickDisplay(page).textContent())?.trim(),
    uart: (await uartText(page).inputValue()).slice(initialUart.length),
    led: (await ledStatus(page).textContent())?.trim(),
    bytes: await savedBytes(page),
  };

  const other = await browser.newContext();
  try {
    const opened = await other.newPage();
    await opened.goto(url);
    await expect(opened.getByRole("status").filter({ hasText: "snapshot at tick" })).toBeVisible();
    await advance(opened);
    expect((await tickDisplay(opened).textContent())?.trim()).toBe(expected.tick);
    expect(await uartText(opened).inputValue()).toBe(expected.uart);
    expect((await ledStatus(opened).textContent())?.trim()).toBe(expected.led);
    expect(await savedBytes(opened)).toEqual(expected.bytes);
  } finally { await other.close(); }
});
