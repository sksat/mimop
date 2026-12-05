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
    await page.goto("/");
    // Ensure Pico is selected (clear any leftover board selection)
    await page.evaluate(() => localStorage.removeItem("essiun:board"));
    await page.reload();
    await expect(page.getByRole("heading", { name: "essiun" })).toBeVisible();
  });

  test("shows initial UI with WASM loaded", async ({ page }) => {
    await expect(page.getByRole("heading", { name: "essiun" })).toBeVisible();
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("pico");
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("No firmware");
    await expect(page.getByText("0 ticks")).toBeVisible();

    // Buttons disabled before ELF load
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
    await expect(page.getByRole("button", { name: "Step" })).toBeDisabled();
  });

  test("loads ELF and enables controls", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
    await expect(page.getByRole("button", { name: "Step" })).toBeEnabled();
    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.locator(".led-status-text").getByText("OFF")).toBeVisible();
  });

  test("step advances tick", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Step" }).click();

    // Tick should advance from 0
    await expect(page.getByText("0 ticks")).not.toBeVisible();
  });

  test("run executes blink and turns LED on", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // Should show Running status and Pause button
    await expect(page.getByText("Running")).toBeVisible();
    await expect(page.getByRole("button", { name: "Pause" })).toBeVisible();

    // LED should turn on
    await expect(page.locator(".led-status-text").getByText("ON")).toBeVisible({ timeout: 5000 });
  });

  test("pause stops execution", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByText("Running")).toBeVisible();

    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeVisible();

    // Tick should be frozen — record it and verify it doesn't change
    const tickText = await page.getByText(/ticks/).textContent();
    await page.waitForTimeout(500);
    const tickTextAfter = await page.getByText(/ticks/).textContent();
    expect(tickText).toBe(tickTextAfter);
  });

  test("UART output displays for dma_uart_tx firmware", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // Wait for UART output to appear.
    // UI-7 added an RX input textbox — target the output textarea by its accessible name.
    const textarea = page.getByRole("textbox", { name: "UART0 Output (output)" });
    await expect(textarea).toHaveValue(/hello/, { timeout: 5000 });
  });

  test("loading new ELF resets state", async ({ page }) => {
    // Load and run blink
    let fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    let fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.locator(".led-status-text").getByText("ON")).toBeVisible({ timeout: 5000 });
    await page.getByRole("button", { name: "Pause" }).click();
    // Wait for Paused state so ElfLoader is re-enabled
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Load different firmware — should reset
    fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.locator(".led-status-text").getByText("OFF")).toBeVisible();
  });

  test("blink_toggle LED toggles between ON and OFF", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(
      path.join(FIRMWARE_DIR, "blink_toggle.elf"),
    );

    await page.getByRole("button", { name: "Run", exact: true }).click();

    const ledStatus = page.locator(".led-status-text");

    // LED should turn ON first (GPIO init sets it high)
    await expect(ledStatus.getByText("ON")).toBeVisible({ timeout: 5000 });

    // LED should toggle OFF after ~500ms virtual delay
    // At ~500K steps/frame, this takes a few seconds of real time
    await expect(ledStatus.getByText("OFF")).toBeVisible({ timeout: 15000 });

    // LED should toggle back ON
    await expect(ledStatus.getByText("ON")).toBeVisible({ timeout: 15000 });
  });

  test("shows emulation speed while running", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // Speed indicator should appear after ~500ms measurement interval
    await expect(page.getByText(/realtime/)).toBeVisible({ timeout: 3000 });
  });

  test("speed selector is visible with default 'Unlimited'", async ({ page }) => {
    const select = page.getByRole("combobox", { name: /speed/i });
    await expect(select).toBeVisible();
    await expect(select).toHaveValue("unlimited");
  });

  test("changing speed selector updates value", async ({ page }) => {
    const select = page.getByRole("combobox", { name: /speed/i });
    await select.selectOption("1");
    await expect(select).toHaveValue("1");
  });
});
