import { boardButton, chooseBoard, openFile } from "./app";
import { test, expect } from "@playwright/test";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIRMWARE_DIR = path.resolve(
  __dirname,
  "../../soc/rp2040/tests/firmware",
);

test.describe("Board Selection", () => {
  test.beforeEach(async ({ page }) => {
    // Clear localStorage to start with default board (Pico)
    await page.goto("/?board=pico");
    await page.evaluate(() => localStorage.clear());
    await page.reload();
    await expect(page.getByRole("heading", { name: "mimop" })).toBeVisible();
  });

  test("defaults to Pico board", async ({ page }) => {
    await expect(boardButton(page)).toHaveAttribute("data-board", "pico");
    await expect(boardButton(page)).toContainText("Pico");
  });

  test("switches to XIAO RP2040", async ({ page }) => {
    await chooseBoard(page, "xiao-rp2040");

    await expect(boardButton(page)).toHaveAttribute("data-board", "xiao-rp2040");
    // XIAO pin labels should be visible
    await expect(page.getByText("D0/A0", { exact: true })).toBeVisible();
    await expect(page.getByText("D10/MOSI")).toBeVisible();
  });

  test("board selection persists across reload", async ({ page }) => {
    await chooseBoard(page, "xiao-rp2040");
    await expect(boardButton(page)).toHaveAttribute("data-board", "xiao-rp2040");

    await page.reload();

    await expect(boardButton(page)).toHaveAttribute("data-board", "xiao-rp2040");
    await expect(boardButton(page)).toContainText("XIAO RP2040");
  });

  test("switching board resets emulator state", async ({ page }) => {
    // Load firmware on Pico
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();

    // Run briefly
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByText("Running")).toBeVisible();
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Switch to XIAO — state should reset
    await chooseBoard(page, "xiao-rp2040");

    await expect(boardButton(page)).toHaveAttribute("data-board", "xiao-rp2040");
    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  });

  test("selector remains enabled while running (key remount pattern)", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByText("Running")).toBeVisible();

    // Selector stays enabled — switching boards cleanly remounts the workbench
    const selector = boardButton(page);
    await expect(selector).toBeEnabled();
  });

  test("XIAO board loads and runs UART firmware", async ({ page }) => {
    // Switch to XIAO
    await chooseBoard(page, "xiao-rp2040");
    await expect(boardButton(page)).toHaveAttribute("data-board", "xiao-rp2040");

    // Load UART firmware (board-agnostic)
    await openFile(page, path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // UART output should appear.
    // UI-7 added an RX input textbox — target the output textarea by its accessible name.
    const textarea = page.getByRole("textbox", { name: "UART0 Output (output)" });
    await expect(textarea).toHaveValue(/hello/, { timeout: 5000 });
  });

  test("switching back to Pico from XIAO works", async ({ page }) => {

    // Go to XIAO
    await chooseBoard(page, "xiao-rp2040");
    await expect(boardButton(page)).toHaveAttribute("data-board", "xiao-rp2040");

    // Back to Pico
    await chooseBoard(page, "pico");
    await expect(boardButton(page)).toHaveAttribute("data-board", "pico");
    // Pico pin labels
    await expect(page.locator(".pico-board-labels").getByText("GP0")).toBeVisible();
  });
});

test("the address names the board and opens it elsewhere", async ({ page, browser }) => {
  await page.goto("/?board=pico");
  await expect(page).toHaveURL(/[?]board=pico$/);
  await chooseBoard(page, "xiao-rp2350");
  await expect(page).toHaveURL(/[?]board=xiao-rp2350$/);
  const other = await (await browser.newContext()).newPage();
  await other.goto(page.url());
  await expect(boardButton(other)).toHaveAttribute("data-board", "xiao-rp2350");
  await other.context().close();
});

test("board images appear together below the trigger and the list scrolls independently", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 568 });
  await page.goto("/?board=pico");
  const button = boardButton(page);
  await expect(button).toBeEnabled();
  await button.press("Space");
  const list = page.getByRole("listbox", { name: "Boards" });
  const box = (await list.boundingBox())!;
  const trigger = (await button.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(trigger.y + trigger.height);
  expect(box.width).toBe(390);
  expect(box.y + box.height).toBeLessThanOrEqual(568);
  await expect(list.locator("img").first()).toBeVisible();
  expect(await list.locator("img").evaluateAll(images => images.every(img => (img as HTMLImageElement).naturalWidth > 0))).toBe(true);
  await page.keyboard.press("End");
  await expect(list.getByRole("option", { name: "Arduino UNO" })).toBeInViewport({ ratio: 1 });
  await page.keyboard.press("Escape");
  await expect(button).toBeFocused();
});
