import { firmwareMenu } from "./app";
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
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("pico");
    const selector = page.getByRole("combobox", { name: "Board" });
    await expect(selector).toHaveValue("pico");
  });

  test("switches to XIAO RP2040", async ({ page }) => {
    const selector = page.getByRole("combobox", { name: "Board" });
    await selector.selectOption("xiao-rp2040");

    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("xiao-rp2040");
    // XIAO pin labels should be visible
    await expect(page.getByText("D0/A0", { exact: true })).toBeVisible();
    await expect(page.getByText("D10/MOSI")).toBeVisible();
  });

  test("board selection persists across reload", async ({ page }) => {
    const selector = page.getByRole("combobox", { name: "Board" });
    await selector.selectOption("xiao-rp2040");
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("xiao-rp2040");

    await page.reload();

    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("xiao-rp2040");
    await expect(selector).toHaveValue("xiao-rp2040");
  });

  test("switching board resets emulator state", async ({ page }) => {
    // Load firmware on Pico
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();

    // Run briefly
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByText("Running")).toBeVisible();
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Switch to XIAO — state should reset
    const selector = page.getByRole("combobox", { name: "Board" });
    await selector.selectOption("xiao-rp2040");

    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("xiao-rp2040");
    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeDisabled();
  });

  test("selector remains enabled while running (key remount pattern)", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByText("Running")).toBeVisible();

    // Selector stays enabled — switching boards cleanly remounts the workbench
    const selector = page.getByRole("combobox", { name: "Board" });
    await expect(selector).toBeEnabled();
  });

  test("XIAO board loads and runs UART firmware", async ({ page }) => {
    // Switch to XIAO
    const selector = page.getByRole("combobox", { name: "Board" });
    await selector.selectOption("xiao-rp2040");
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("xiao-rp2040");

    // Load UART firmware (board-agnostic)
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "dma_uart_tx.elf"));

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // UART output should appear.
    // UI-7 added an RX input textbox — target the output textarea by its accessible name.
    const textarea = page.getByRole("textbox", { name: "UART0 Output (output)" });
    await expect(textarea).toHaveValue(/hello/, { timeout: 5000 });
  });

  test("switching back to Pico from XIAO works", async ({ page }) => {
    const selector = page.getByRole("combobox", { name: "Board" });

    // Go to XIAO
    await selector.selectOption("xiao-rp2040");
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("xiao-rp2040");

    // Back to Pico
    await selector.selectOption("pico");
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("pico");
    // Pico pin labels
    await expect(page.locator(".pico-board-labels").getByText("GP0")).toBeVisible();
  });
});

test("the address names the board and opens it elsewhere", async ({ page, browser }) => {
  await page.goto("/?board=pico");
  await expect(page).toHaveURL(/[?]board=pico$/);
  await page.getByRole("combobox", { name: "Board", exact: true }).selectOption("xiao-rp2350");
  await expect(page).toHaveURL(/[?]board=xiao-rp2350$/);
  const other = await (await browser.newContext()).newPage();
  await other.goto(page.url());
  await expect(other.getByRole("combobox", { name: "Board", exact: true })).toHaveValue("xiao-rp2350");
  await other.context().close();
});
