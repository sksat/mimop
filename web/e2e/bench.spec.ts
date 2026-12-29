import { firmwareMenu } from "./app";
import { test, expect } from "@playwright/test";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIRMWARE_DIR = path.resolve(__dirname, "../../soc/rp2040/tests/firmware");

test.describe("Browser benchmark", () => {
  test("measure emulation speed with blink_simple", async ({ page }) => {
    await page.goto("/?board=pico");

    // Load firmware
    const fileChooserPromise = page.waitForEvent("filechooser");
    await firmwareMenu(page);
    await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Open ELF…" }).click();
    const fileChooser = await fileChooserPromise;
    await fileChooser.setFiles(path.join(FIRMWARE_DIR, "blink_simple.elf"));

    // Compare throughput without the real-time cap.
    const select = page.getByRole("combobox", { name: /speed/i });
    await select.selectOption({ label: "Max" });

    // Run
    await page.getByRole("button", { name: "Run", exact: true }).click();

    // Wait for speed indicator to stabilize (3 measurement intervals)
    await expect(page.getByText(/realtime/)).toBeVisible({ timeout: 5000 });
    await page.waitForTimeout(2000);

    // Read the realtime% value
    const speedText = await page.getByText(/realtime/).textContent();
    // formatSpeed shows "NN.N% realtime" below 1x and "N.Nx realtime"
    // at or above 1x (the emulator now runs blink_simple faster than a
    // real Pico).
    const match = speedText?.match(/([\d.]+)(%|x)\s*realtime/);
    expect(match).toBeTruthy();
    const pctRealtime =
      match![2] === "x" ? parseFloat(match![1]) * 100 : parseFloat(match![1]);

    // Pause to get stable tick count
    await page.getByRole("button", { name: "Pause" }).click();
    const tickText = await page.getByText(/ticks/).textContent();
    const tickMatch = tickText?.match(/([\d,]+)\s*ticks/);
    const ticks = parseInt(tickMatch![1].replace(/,/g, ""), 10);

    console.log(`\n=== Browser Benchmark ===`);
    console.log(`Ticks executed: ${ticks.toLocaleString()}`);
    console.log(`Realtime: ${pctRealtime}%`);
    console.log(`========================\n`);

    // Sanity check: should be at least 5% realtime
    expect(pctRealtime).toBeGreaterThan(5);
  });
});
