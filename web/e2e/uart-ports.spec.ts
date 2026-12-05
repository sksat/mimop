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

/**
 * WF-D: every pane is addressed through its port-specific accessible
 * name. With two UART terminals mounted at once, a bare "UART Output" or
 * a `.uart-container textarea` locator would resolve to whichever pane
 * came first and quietly pass even when the ports are crossed — the one
 * bug these tests exist to catch.
 */
function outputPane(page: Page, port: number) {
  return page.getByRole("textbox", { name: `UART${port} Output (output)` });
}

function rxInput(page: Page, port: number) {
  return page.getByRole("textbox", { name: `Send to UART${port}` });
}

async function loadDualUartFirmware(page: Page) {
  const fileChooserPromise = page.waitForEvent("filechooser");
  await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
  const fileChooser = await fileChooserPromise;
  await fileChooser.setFiles(DUAL_UART_ELF);
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
}

test.describe("WF-D: per-port UART panes", () => {
  test.beforeEach(async ({ page }) => {
    requireFirmware(DUAL_UART_ELF);
    await page.goto("/");
    // Pico has two UARTs; clear any leftover board selection.
    await page.evaluate(() => localStorage.removeItem("essiun:board"));
    await page.reload();
    await expect(page.getByRole("heading", { name: "essiun" })).toBeVisible();
  });

  test("shows a pane for each of the Pico's two UARTs", async ({ page }) => {
    // Both panes are mounted up front, before any firmware runs — the
    // M3 stacked layout, as opposed to a tab or a port selector that
    // would leave UART1 undiscoverable until the user goes looking.
    await expect(page.getByRole("heading", { name: "Output" })).toBeVisible();
    await expect(page.getByRole("button", { name: /^UART0\b/ })).toHaveAttribute("aria-expanded", "false");
    await expect(page.getByRole("button", { name: /^UART1\b/ })).toHaveAttribute("aria-expanded", "false");
  });

  test("routes concurrent UART0 and UART1 output to their own panes", async ({
    page,
  }) => {
    await loadDualUartFirmware(page);
    await page.getByRole("button", { name: "Run", exact: true }).click();

    await expect(outputPane(page, 0)).toHaveValue(/port0 ready/, {
      timeout: 5000,
    });
    await expect(outputPane(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });

    // Cross-contamination check. Both banners are now on screen, so a
    // pane holding the *other* port's banner means the worker tagged
    // its events with the wrong port (or reused one tag for both).
    await expect(outputPane(page, 0)).not.toHaveValue(/port1/);
    await expect(outputPane(page, 1)).not.toHaveValue(/port0/);
  });


  test("keeps both panes visible and focus in UART1 while UART0 is collapsed", async ({ page }) => {
    await loadDualUartFirmware(page);
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(outputPane(page, 0)).toHaveValue(/port0 ready/);
    await expect(outputPane(page, 1)).toHaveValue(/port1 ready/);
    await page.getByRole("button", { name: /^UART0\b/ }).click();
    const input = rxInput(page, 1);
    await input.fill("ping-one");
    await input.press("Enter");
    await expect(outputPane(page, 1)).toHaveValue(/ping-one/);
    await expect(input).toBeFocused();
    await expect(page.getByRole("button", { name: /^UART0\b/ })).toHaveAttribute("aria-expanded", "false");
    await expect(page.getByText(/New output:/)).toHaveCount(0);
  });

  test("delivers UART1 keystrokes to UART1's RX FIFO", async ({ page }) => {
    await loadDualUartFirmware(page);
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(outputPane(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });

    // The firmware echoes each byte back out the UART it arrived on, so
    // the echo landing in the UART1 pane is proof the byte reached
    // UART1's RX FIFO — not merely that the UI drew it there.
    await rxInput(page, 1).fill("ping-one");
    await rxInput(page, 1).press("Enter");

    await expect(outputPane(page, 1)).toHaveValue(/ping-one/, {
      timeout: 5000,
    });
    // A `pushUartRx` closure that captured port 0 (or a bridge that
    // defaulted the port) would echo this into the UART0 pane instead.
    await expect(outputPane(page, 0)).not.toHaveValue(/ping-one/);
  });

  test("delivers UART0 keystrokes to UART0's RX FIFO", async ({ page }) => {
    await loadDualUartFirmware(page);
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(outputPane(page, 0)).toHaveValue(/port0 ready/, {
      timeout: 5000,
    });

    await rxInput(page, 0).fill("ping-zero");
    await rxInput(page, 0).press("Enter");

    await expect(outputPane(page, 0)).toHaveValue(/ping-zero/, {
      timeout: 5000,
    });
    await expect(outputPane(page, 1)).not.toHaveValue(/ping-zero/);
  });

  test("keeps both directions straight when both ports are driven", async ({
    page,
  }) => {
    // The end-to-end shape of the feature: two ports transmitting and
    // receiving at the same time, each staying in its own lane.
    await loadDualUartFirmware(page);
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(outputPane(page, 0)).toHaveValue(/port0 ready/, {
      timeout: 5000,
    });
    await expect(outputPane(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });

    await rxInput(page, 0).fill("alpha");
    await rxInput(page, 0).press("Enter");
    await rxInput(page, 1).fill("bravo");
    await rxInput(page, 1).press("Enter");

    await expect(outputPane(page, 0)).toHaveValue(/alpha/, { timeout: 5000 });
    await expect(outputPane(page, 1)).toHaveValue(/bravo/, { timeout: 5000 });
    await expect(outputPane(page, 0)).not.toHaveValue(/bravo/);
    await expect(outputPane(page, 1)).not.toHaveValue(/alpha/);
  });

  test("clears every port's pane when new firmware is loaded", async ({
    page,
  }) => {
    await loadDualUartFirmware(page);
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(outputPane(page, 1)).toHaveValue(/port1 ready/, {
      timeout: 5000,
    });
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // blink_simple prints nothing on either UART, so anything left in a
    // pane afterwards is the previous firmware's output leaking through
    // — the failure a UART0-only reset used to produce on port 1.
    requireFirmware(path.join(FIRMWARE_DIR, "blink_simple.elf"));
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    await expect(page.getByText("0 ticks")).toBeVisible();
    await expect(page.getByRole("button", { name: /^UART0\b/ })).toHaveAttribute("aria-expanded", "false");
    await expect(page.getByRole("button", { name: /^UART1\b/ })).toHaveAttribute("aria-expanded", "false");
  });

  test("shows only UART0 for the single-USART Arduino UNO", async ({
    page,
  }) => {
    await page.evaluate(() =>
      localStorage.setItem("essiun:board", "arduino-uno"),
    );
    await page.reload();
    await expect(page.getByRole("combobox", { name: "Board" })).toHaveValue("arduino-uno");

    await expect(page.getByRole("button", { name: /^UART0\b/ })).toBeVisible();
    await expect(page.getByRole("button", { name: /^UART1\b/ })).toHaveCount(0);
  });
});
