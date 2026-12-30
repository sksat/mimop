import { boardButton, showTerminal, openFile, run, pause, uartText, uartSend, terminalScreen } from "./app";
import { test, expect, type Page } from "@playwright/test";
import path from "path";
import fs from "fs";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIRMWARE_DIR = path.resolve(__dirname, "../../soc/rp2040/tests/firmware");
const DUAL_UART_ELF = path.join(FIRMWARE_DIR, "uart_dual_echo.elf");

/** Skip locally when the firmware ELF (gitignored) is not built; CI must have it. */
function requireFirmware(filePath: string): void {
  if (fs.existsSync(filePath)) return;
  const reason = `firmware not built: ${filePath} (build with make -C soc/rp2040/tests/firmware)`;
  if (process.env.CI) throw new Error(reason);
  test.skip(true, reason);
}

async function loadDualUartFirmware(page: Page) {
  await openFile(page, DUAL_UART_ELF);
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
}

test.describe("WF-D: per-port UART panes", () => {
  test.beforeEach(async ({ page }) => {
    requireFirmware(DUAL_UART_ELF);
    await page.goto("/?board=pico");
    // Pico has two UARTs; clear any leftover board selection.
    await page.evaluate(() => localStorage.removeItem("mimop:board"));
    await page.reload();
    await expect(page.getByRole("heading", { name: "mimop" })).toBeVisible();
  });

  test("shows a pane for each of the Pico's two UARTs", async ({ page }) => {
    await showTerminal(page);
    await expect(page.getByRole("button", { name: /^UART0\b/ })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("button", { name: /^UART1\b/ })).toHaveAttribute("aria-pressed", "false");
  });

  test("routes concurrent UART0 and UART1 output to their own panes", async ({
    page,
  }) => {
    await loadDualUartFirmware(page);
    await run(page);

    await expect(uartText(page, 0)).toHaveValue(/port0 ready/, {
      timeout: 5000,
    });
    await expect(uartText(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });

    // Cross-contamination check. Both banners are now on screen, so a
    // pane holding the *other* port's banner means the worker tagged
    // its events with the wrong port (or reused one tag for both).
    await expect(uartText(page, 0)).not.toHaveValue(/port1/);
    await expect(uartText(page, 1)).not.toHaveValue(/port0/);
  });


  test("marks unread traffic and keeps focus in the selected UART1 input", async ({ page }) => {
    await loadDualUartFirmware(page);
    await run(page);
    await expect(uartText(page, 0)).toHaveValue(/port0 ready/);
    await expect(uartText(page, 1)).toHaveValue(/port1 ready/);
    await expect(page.getByRole("button", { name: "UART1" })).toHaveAttribute("data-unread", "true");
    const input = await uartSend(page, 1, "ping-one");
    await expect(uartText(page, 1)).toHaveValue(/ping-one/);
    await expect(input).toBeFocused();
    await expect(page.getByRole("button", { name: "UART1" })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("button", { name: "UART1" })).toHaveAttribute("data-unread", "false");
    await expect.poll(() => terminalScreen(page)).toContain("ping-one");
  });

  test("delivers UART1 keystrokes to UART1's RX FIFO", async ({ page }) => {
    await loadDualUartFirmware(page);
    await run(page);
    await expect(uartText(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });

    // The firmware echoes each byte back out the UART it arrived on, so
    // the echo landing in the UART1 pane is proof the byte reached
    // UART1's RX FIFO — not merely that the UI drew it there.
    await uartSend(page, 1, "ping-one");

    await expect(uartText(page, 1)).toHaveValue(/ping-one/, {
      timeout: 5000,
    });
    // A `pushUartRx` closure that captured port 0 (or a bridge that
    // defaulted the port) would echo this into the UART0 pane instead.
    await expect(uartText(page, 0)).not.toHaveValue(/ping-one/);
  });

  test("delivers UART0 keystrokes to UART0's RX FIFO", async ({ page }) => {
    await loadDualUartFirmware(page);
    await run(page);
    await expect(uartText(page, 0)).toHaveValue(/port0 ready/, {
      timeout: 5000,
    });

    await uartSend(page, 0, "ping-zero");

    await expect(uartText(page, 0)).toHaveValue(/ping-zero/, {
      timeout: 5000,
    });
    await expect(uartText(page, 1)).not.toHaveValue(/ping-zero/);
  });

  test("keeps both directions straight when both ports are driven", async ({
    page,
  }) => {
    // The end-to-end shape of the feature: two ports transmitting and
    // receiving at the same time, each staying in its own lane.
    await loadDualUartFirmware(page);
    await run(page);
    await expect(uartText(page, 0)).toHaveValue(/port0 ready/, {
      timeout: 5000,
    });
    await expect(uartText(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });

    await uartSend(page, 0, "alpha");
    await uartSend(page, 1, "bravo");

    await expect(uartText(page, 0)).toHaveValue(/alpha/, { timeout: 5000 });
    await expect(uartText(page, 1)).toHaveValue(/bravo/, { timeout: 5000 });
    await expect(uartText(page, 0)).not.toHaveValue(/bravo/);
    await expect(uartText(page, 1)).not.toHaveValue(/alpha/);
  });

  test("clears every port's pane when new firmware is loaded", async ({
    page,
  }) => {
    await loadDualUartFirmware(page);
    await run(page);
    await expect(uartText(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });
    await pause(page);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // blink_simple prints nothing on either UART, so anything left in a
    // pane afterwards is the previous firmware's output leaking through
    // — the failure a UART0-only reset used to produce on port 1.
    requireFirmware(path.join(FIRMWARE_DIR, "blink_simple.elf"));
    await openFile(page, path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await expect(page.getByRole("button", { name: "Terminal", exact: true })).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(uartText(page)).toHaveValue("");
    await expect(uartText(page, 1)).toHaveValue("");
    await expect(page.getByRole("button", { name: /^UART0\b/ })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("button", { name: /^UART1\b/ })).toHaveAttribute("aria-pressed", "false");
  });

  test("shows only UART0 for the single-USART Arduino UNO", async ({
    page,
  }) => {
    await page.goto("/?board=arduino-uno");
    await expect(boardButton(page)).toHaveAttribute("data-board", "arduino-uno");

    await showTerminal(page);
    await expect(page.getByText("UART0", { exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: /^UART0\b/ })).toHaveCount(0);
    await expect(page.getByRole("button", { name: /^UART1\b/ })).toHaveCount(0);
  });
});
