import { test, expect } from "@playwright/test";
import path from "path";
import fs from "fs";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIRMWARE_DIR = path.resolve(__dirname, "../../soc/rp2040/tests/firmware");
const RTT_FIRMWARE = path.resolve(
  __dirname,
  "../../soc/rp2040/tests/firmware-rtt/target/thumbv6m-none-eabi/release/rtt_hello",
);
const DEFMT_FIRMWARE = path.resolve(
  __dirname,
  "../../soc/rp2040/tests/firmware-defmt/target/thumbv6m-none-eabi/release/defmt_hello",
);

/** Skip test if firmware ELF is not built (gitignored build artifact). */
function requireFirmware(filePath: string): void {
  test.skip(
    !fs.existsSync(filePath),
    `firmware not built: ${path.basename(filePath)} (build with cargo build --release in the firmware workspace)`,
  );
}

test.describe("RTT/defmt browser integration", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/");
    await page.evaluate(() => localStorage.removeItem("essiun:board"));
    await page.reload();
    await expect(
      page.getByRole("heading", { name: "essiun" }),
    ).toBeVisible();
  });

  test("shows warning banner for non-RTT firmware", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "bare_blink.elf"));

    // Warning banner should appear
    await expect(page.locator(".warning-banner")).toBeVisible();
    await expect(page.locator(".warning-banner")).toContainText(
      "_SEGGER_RTT",
    );

    // RTT/defmt output panel should NOT appear
    await expect(
      page.locator(".uart-label", { hasText: "defmt Output" }),
    ).not.toBeVisible();
    await expect(
      page.locator(".uart-label", { hasText: "RTT Output" }),
    ).not.toBeVisible();
  });

  test("warning disappears when loading RTT firmware", async ({ page }) => {
    requireFirmware(DEFMT_FIRMWARE);

    // First load non-RTT firmware to show warning
    let fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    let fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "bare_blink.elf"));
    await expect(page.locator(".warning-banner")).toBeVisible();

    // Now load defmt firmware — warning should disappear
    fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(DEFMT_FIRMWARE);
    await expect(page.locator(".warning-banner")).not.toBeVisible();
  });

  test("defmt firmware shows decoded output in defmt panel", async ({
    page,
  }) => {
    requireFirmware(DEFMT_FIRMWARE);

    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(DEFMT_FIRMWARE);

    await page.getByRole("button", { name: "Run" }).click();

    // defmt Output panel should appear with decoded messages
    await expect(page.getByText("defmt Output")).toBeVisible({
      timeout: 10000,
    });
    const rttTextarea = page.locator("textarea").nth(1);
    await expect(rttTextarea).toHaveValue(/Hello defmt!/, { timeout: 10000 });
    await expect(rttTextarea).toHaveValue(/answer = 42/, { timeout: 10000 });
  });

  test("raw RTT firmware shows output in RTT panel", async ({ page }) => {
    requireFirmware(RTT_FIRMWARE);

    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(RTT_FIRMWARE);

    await page.getByRole("button", { name: "Run" }).click();

    // RTT Output panel should appear with raw text
    await expect(page.getByText("RTT Output")).toBeVisible({ timeout: 10000 });
    const rttTextarea = page.locator("textarea").nth(1);
    await expect(rttTextarea).toHaveValue(/Hello RTT!/, { timeout: 10000 });
  });

  test("reloading firmware clears RTT output", async ({ page }) => {
    requireFirmware(DEFMT_FIRMWARE);

    // Load and run defmt firmware
    let fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    let fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(DEFMT_FIRMWARE);
    await page.getByRole("button", { name: "Run" }).click();
    await expect(page.getByText("defmt Output")).toBeVisible({
      timeout: 10000,
    });
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Reload with non-RTT firmware
    fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("toolbar", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "bare_blink.elf"));

    // defmt panel should disappear, warning should appear
    await expect(
      page.locator(".uart-label", { hasText: "defmt Output" }),
    ).not.toBeVisible();
    await expect(page.locator(".warning-banner")).toBeVisible();
  });
});
