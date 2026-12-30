import { boardButton, openFile, run, pause, uartText } from "./app";
import { test, expect } from "@playwright/test";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIRMWARE_DIR = path.resolve(
  __dirname,
  "../../soc/rp2040/tests/firmware",
);

test.describe("Emulator Web UI", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/?board=pico");
    // Ensure Pico is selected (clear any leftover board selection)
    await page.evaluate(() => localStorage.removeItem("mimop:board"));
    await page.reload();
    await expect(page.getByRole("heading", { name: "mimop" })).toBeVisible();
  });

  test("shows initial UI with WASM loaded", async ({ page }) => {
    await expect(page.getByRole("heading", { name: "mimop" })).toBeVisible();
    await expect(boardButton(page)).toHaveAttribute("data-board", "pico");
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("No firmware");
    await expect(page.getByText("0 ticks")).toBeVisible();

    // Buttons disabled before ELF load
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
    await expect(page.getByRole("button", { name: "Step" })).toBeDisabled();
  });

  test("loads ELF and enables controls", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
    await expect(page.getByRole("button", { name: "Step" })).toBeEnabled();
    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.locator(".led-status-text").getByText("OFF")).toBeVisible();
  });

  test("step advances tick", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Step" }).click();

    // Tick should advance from 0
    await expect(page.getByText("0 ticks")).not.toBeVisible();
  });

  test("run executes blink and turns LED on", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await run(page);

    // Should show Running status and Pause button
    await expect(page.getByText("Running")).toBeVisible();
    await expect(page.getByRole("button", { name: "Pause" })).toBeVisible();

    // LED should turn on
    await expect(page.locator(".led-status-text").getByText("ON")).toBeVisible({ timeout: 5000 });
  });

  test("pause stops execution", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await run(page);
    await expect(page.getByText("Running")).toBeVisible();

    await pause(page);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeVisible();

    // Tick should be frozen — record it and verify it doesn't change
    const tickText = await page.getByText(/\d ticks/).textContent();
    await page.waitForTimeout(500);
    const tickTextAfter = await page.getByText(/\d ticks/).textContent();
    expect(tickText).toBe(tickTextAfter);
  });

  test("UART output displays for dma_uart_tx firmware", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await run(page);

    // Wait for UART output to appear.
    const output = uartText(page);
    await expect(output).toHaveValue(/hello/, { timeout: 5000 });
  });

  test("loading new ELF resets state", async ({ page }) => {
    // Load and run blink
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));
    await run(page);
    await expect(page.locator(".led-status-text").getByText("ON")).toBeVisible({ timeout: 5000 });
    await pause(page);
    // Wait for Paused state so ElfLoader is re-enabled
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Load different firmware — should reset
    await openFile(page, path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.locator(".led-status-text").getByText("OFF")).toBeVisible();
  });

  test("blink_toggle LED toggles between ON and OFF", async ({ page }) => {
    await openFile(page,
      path.join(FIRMWARE_DIR, "blink_toggle.elf"),
    );

    await run(page);

    const ledStatus = page.locator(".led-status-text");

    // LED should turn ON first (GPIO init sets it high)
    await expect(ledStatus.getByText("ON")).toBeVisible({ timeout: 5000 });

    // The LED blinks once a second. The default retry of toBeVisible settles at
    // the same period and can keep meeting the LED in the same state.
    // Playwright empties the array of intervals, so each call needs its own.
    const shows = (level: string) =>
      expect.poll(() => ledStatus.textContent(), { timeout: 15000, intervals: [130] }).toContain(level);
    await shows("OFF");
    await shows("ON");
  });

  test("shows emulation speed while running", async ({ page }) => {
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await run(page);

    // Speed indicator should appear after ~500ms measurement interval
    await expect(page.locator(".toolbar-run .speed-actual")).toContainText(/\dx/, { timeout: 3000 });
  });

  test("speed selector is visible with default 1x", async ({ page }) => {
    const select = page.getByRole("combobox", { name: /speed/i });
    await expect(select).toBeVisible();
    await expect(select).toHaveValue("1");
  });

  test("changing speed selector updates value", async ({ page }) => {
    const select = page.getByRole("combobox", { name: /speed/i });
    await select.selectOption({ label: "Max" });
    await expect(select).toHaveValue("unlimited");
  });
});
