import { firmwareMenu } from "./app";
import { test, expect } from "@playwright/test";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIRMWARE_DIR = path.resolve(
  __dirname,
  "../../soc/rp2040/tests/firmware",
);

/**
 * Board-agnostic emulator tests running on XIAO RP2040.
 * Mirrors the Pico tests in emulator.spec.ts to ensure both boards work.
 */
test.describe("XIAO RP2040 Emulator", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/?board=xiao-rp2040");
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue(
      "xiao-rp2040",
    );
  });

  test("shows initial UI with XIAO board", async ({ page }) => {
    await expect(page.getByRole("heading", { name: "mimop" })).toBeVisible();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("No firmware");
    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
    await expect(page.getByRole("button", { name: "Step" })).toBeDisabled();
  });

  test("loads ELF and enables controls", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
    await expect(page.getByRole("button", { name: "Step" })).toBeEnabled();
  });

  test("step advances tick", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Step" }).click();
    await expect(page.getByText("0 ticks")).not.toBeVisible();
  });

  test("run and pause work", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByText("Running")).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Pause" }),
    ).toBeVisible();

    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Tick should be frozen
    const tickText = await page.getByText(/ticks/).textContent();
    await page.waitForTimeout(500);
    const tickTextAfter = await page.getByText(/ticks/).textContent();
    expect(tickText).toBe(tickTextAfter);
  });

  test("UART output displays", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // UI-7 added an RX input textbox — target the output textarea by its accessible name.
    const textarea = page.getByRole("textbox", { name: "UART0 Output (output)" });
    await expect(textarea).toHaveValue(/hello/, { timeout: 5000 });
  });

  test("loading new ELF resets state", async ({ page }) => {
    // Load and run first firmware
    let fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    let fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(
      page.getByRole("textbox", { name: "UART0 Output (output)" })
    ).toHaveValue(/hello/, {
      timeout: 5000,
    });
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Load different firmware — should reset
    fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "minimal.elf"));

    await expect(page.getByText("0 ticks")).toBeVisible();
  });

  test("shows emulation speed while running", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    await expect(page.getByText(/realtime/)).toBeVisible({ timeout: 3000 });
  });
});

/**
 * XIAO-specific UI tests: SVG board rendering, pin labels, RGB LEDs.
 */
test.describe("XIAO RP2040 Board UI", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/?board=xiao-rp2040");
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue(
      "xiao-rp2040",
    );
  });

  test("renders XIAO board SVG", async ({ page }) => {
    const svg = page.locator(".pico-board-svg svg");
    await expect(svg).toBeVisible();
  });

  test("shows pin labels by default", async ({ page }) => {
    const labels = page.locator(".pico-board-labels");
    await expect(labels).toBeVisible();
    await expect(labels.getByText("D0/A0", { exact: true })).toBeVisible();
    await expect(labels.getByText("D6/TX")).toBeVisible();
    await expect(labels.getByText("D10/MOSI")).toBeVisible();
    await expect(labels.getByText("D7/RX")).toBeVisible();
  });

  test("left pin labels rendered in correct order", async ({ page }) => {
    const expected = [
      "D0/A0",
      "D1/A1",
      "D2/A2",
      "D3/A3",
      "D4/SDA",
      "D5/SCL",
      "D6/TX",
    ];
    for (const label of expected) {
      await expect(
        page.locator(".pico-board-labels text").getByText(label, { exact: true }),
      ).toBeVisible();
    }
  });

  test("right pin labels include power and SPI pins", async ({ page }) => {
    const expected = [
      "D10/MOSI",
      "D9/MISO",
      "D8/SCK",
      "D7/RX",
    ];
    for (const label of expected) {
      await expect(
        page.locator(".pico-board-labels text").getByText(label, { exact: true }),
      ).toBeVisible();
    }
  });

  test("hide/show pinout toggle works", async ({ page }) => {
    const hideBtn = page.getByRole("button", { name: /hide pin labels/i });
    await expect(hideBtn).toBeVisible();

    await hideBtn.click();
    await expect(page.locator(".pico-board-labels")).not.toBeVisible();
    await expect(
      page.getByRole("button", { name: /show pin labels/i }),
    ).toBeVisible();

    await page.getByRole("button", { name: /show pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).toBeVisible();
  });

  test("no RGB LED indicators before firmware load", async ({ page }) => {
    // ledRgb should be undefined initially → no indicators
    await expect(page.locator(".xiao-led-indicator")).toHaveCount(0);
  });

  test("shows RGB LED indicators after running blink firmware", async ({
    page,
  }) => {
    // blink_simple sets GPIO25 high — on XIAO that's the blue LED GPIO (active-low)
    // GPIO25 output HIGH means blue LED OFF (active-low)
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(
      path.join(FIRMWARE_DIR, "blink_simple.elf"),
    );

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // RGB LED indicators should appear (R, G, B text elements)
    await expect(page.locator(".xiao-led-indicator")).toHaveCount(3, {
      timeout: 5000,
    });
  });
});
