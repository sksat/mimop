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

/** Skip locally when the firmware ELF (gitignored) is not built; CI must have it. */
function requireFirmware(filePath: string): void {
  if (fs.existsSync(filePath)) return;
  const reason = `firmware not built: ${filePath} (build with cargo build --release in the firmware workspace)`;
  if (process.env.CI) throw new Error(reason);
  test.skip(true, reason);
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

  test("shows a quiet capability note for non-RTT firmware", async ({ page }) => {
    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "bare_blink.elf"));

    await expect(page.getByText("RTT: not used by this firmware (no _SEGGER_RTT symbol)")).toBeVisible();
    await expect(page.getByRole("status").filter({ hasText: "RTT" })).toHaveCount(0);

    // RTT/defmt output panel should NOT appear
    await expect(
      page.getByRole("button", { name: /^defmt$/ }),
    ).not.toBeVisible();
    await expect(
      page.getByRole("button", { name: /^RTT$/ }),
    ).not.toBeVisible();
  });

  test("capability note disappears when loading RTT firmware", async ({ page }) => {
    requireFirmware(DEFMT_FIRMWARE);

    // First load non-RTT firmware to show a capability note
    let fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    let fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "bare_blink.elf"));
    await expect(page.getByText(/RTT: not used by this firmware/)).toBeVisible();

    // Now load defmt firmware — capability note should disappear
    fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(DEFMT_FIRMWARE);
    await expect(page.getByText(/RTT: not used by this firmware/)).not.toBeVisible();
  });

  test("defmt firmware shows decoded output in defmt panel", async ({
    page,
  }) => {
    requireFirmware(DEFMT_FIRMWARE);

    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(DEFMT_FIRMWARE);

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // defmt Output panel should appear with decoded messages
    await expect(page.getByRole("button", { name: /^defmt$/ })).toBeVisible({
      timeout: 10000,
    });
    const rttTextarea = page.getByRole("textbox", { name: "defmt Output (output)" });
    await expect(rttTextarea).toHaveValue(/Hello defmt!/, { timeout: 10000 });
    await expect(rttTextarea).toHaveValue(/answer = 42/, { timeout: 10000 });
  });

  test("raw RTT firmware shows output in RTT panel", async ({ page }) => {
    requireFirmware(RTT_FIRMWARE);

    const fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(RTT_FIRMWARE);

    await page.getByRole("button", { name: "Run", exact: true }).click();

    // RTT Output panel should appear with raw text
    await expect(page.getByRole("button", { name: /^RTT$/ })).toBeVisible({ timeout: 10000 });
    const rttTextarea = page.getByRole("textbox", { name: "RTT Output (output)" });
    await expect(rttTextarea).toHaveValue(/Hello RTT!/, { timeout: 10000 });
  });

  test("reloading firmware clears RTT output", async ({ page }) => {
    requireFirmware(DEFMT_FIRMWARE);

    // Load and run defmt firmware
    let fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    let fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(DEFMT_FIRMWARE);
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByRole("button", { name: /^defmt$/ })).toBeVisible({
      timeout: 10000,
    });
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");

    // Reload with non-RTT firmware
    fileChooserPromise = page.waitForEvent("filechooser");
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "bare_blink.elf"));

    // defmt panel should disappear, capability note should appear
    await expect(
      page.getByRole("button", { name: /^defmt$/ }),
    ).not.toBeVisible();
    await expect(page.getByText(/RTT: not used by this firmware/)).toBeVisible();
  });
});
