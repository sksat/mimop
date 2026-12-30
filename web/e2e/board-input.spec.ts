import { loadExample, run, uartText, chooseBoard, firmwareMenu, connections } from "./app";
import { expect, test } from "@playwright/test";
import { expectMonaco } from "./monaco";

async function loadSample(page: import("@playwright/test").Page, board: string, title: string) {
  await page.goto("/?board=pico");
  await chooseBoard(page, board);
  await firmwareMenu(page);
  await page.getByRole("button", { name: new RegExp(title, "i") }).first().click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "Run", exact: true }).click();
}

test("Pico drive, recorded reset, and replay as scenario", async ({ page }) => {
  await loadSample(page, "pico", "s6|GPIO.*mirror");
  const gp3 = page.locator('.pico-board-labels [data-pin-label="GP3"]');
  await gp3.click();
  await expect(gp3).toHaveAttribute("aria-label", /driven high/);
  await expect(page.locator('.pico-board-labels [data-pin-label="GP4"]')).toHaveAttribute("data-gpio-active", "true");
  await page.getByText(/Recorded inputs \(1\)/).click();
  await expect(page.getByText("GP3 high")).toBeVisible();
  await page.getByRole("button", { name: "RUN (reset)" }).click();
  await expect(page.getByText(/Recorded inputs \(2\)/)).toBeVisible();
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");
  const uart0 = page.locator('textarea[aria-label="UART0 Output (output)"]');
  const uartBefore = await uart0.inputValue();
  const gp4 = page.locator('.pico-board-labels [data-pin-label="GP4"]');
  const gp4Before = await gp4.getAttribute("data-gpio-active");
  const gp3Before = await gp3.getAttribute("aria-label");
  expect(gp3Before).toMatch(/driven high/);
  await page.getByRole("button", { name: "Open as scenario" }).click();
  await expectMonaco(page);
  await expect(page.locator(".monaco-editor")).toContainText("s.gpio(3).set(true)");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(uart0).toHaveValue(uartBefore);
  if (gp4Before === null) await expect(gp4).not.toHaveAttribute("data-gpio-active");
  else await expect(gp4).toHaveAttribute("data-gpio-active", gp4Before);
  await expect(gp3).toHaveAttribute("aria-label", /driven high/);
});

test("UNO D2 drive and keyboard Space", async ({ page }) => {
  await loadSample(page, "arduino-uno", "scenario.*uno|uno.*button");
  const d2 = page.locator('.uno-board-art [role="button"][aria-label^="D2:"]');
  await d2.click();
  await expect(d2).toHaveAttribute("aria-label", /driven high/);
  await expect(page.getByText(/D13 LED ON/)).toBeVisible();
  await d2.focus();
  await page.keyboard.press("Space");
  await expect(d2).toHaveAttribute("aria-label", /driven low/);
  await expect(page.getByText(/Recorded inputs \(2\)/)).toBeVisible();
});

test.describe("phone viewport", () => {
  test.use({ viewport: { width: 390, height: 844 } });
  test("Pico pin list has touch sized controls without horizontal overflow", async ({ page }) => {
    await loadSample(page, "pico", "s6|GPIO.*mirror");
    await connections(page);
    await page.getByText("Drive pins", { exact: true }).click();
    const gp3 = page.locator('.pin-input-list button[aria-label^="GP3:"]');
    await gp3.click();
    await expect(gp3).toHaveText("GP3 · H");
    await expect(page.locator('.pico-board-labels [data-pin-label="GP4"]')).toHaveAttribute("data-gpio-active", "true");
    for (const button of [gp3, page.getByRole("button", { name: "RUN (reset)" })]) {
      const box = await button.boundingBox();
      expect(box).not.toBeNull();
      expect(box!.width).toBeGreaterThanOrEqual(44);
      expect(box!.height).toBeGreaterThanOrEqual(44);
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  });
});

for (const [board, sample, banner] of [
  ["nucleo-f411re", "nucleo-uart-irq", "IRQ ready"],
  ["nucleo-h743zi2", "h743-blink", "clock400"],
  ["xiao-rp2040", "rp2040-uart-echo", "port0 ready"],
  ["arduino-uno", "uno-uart-hello", "Hello"],
]) {
  test(`${board} restarts the firmware from its drawn reset switch`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/?board=${board}`);
    await loadExample(page, sample);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await run(page);
    await expect(uartText(page)).toHaveValue(new RegExp(banner), { timeout: 15000 });
    const reset = page.locator(".workbench-sidebar svg").getByRole("button", { name: "RESET", exact: true });
    await expect(reset).toBeInViewport({ ratio: 1 });
    await reset.click();
    await expect(uartText(page)).toHaveValue(new RegExp(`${banner}.*${banner}`, "s"), { timeout: 15000 });
  });
}

for (const board of ["nucleo-f411re", "nucleo-h743zi2", "xiao-rp2040", "blue-pill", "arduino-uno"]) {
  test(`${board} switches have touch space on a phone`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/?board=${board}`);
    const switches = page.locator(".workbench-sidebar svg .board-switch");
    await expect(switches).toHaveCount(board.startsWith("nucleo-") ? 2 : 1);
    for (const control of await switches.all()) {
      const hits = await control.evaluate(el => {
        const box = el.getBoundingClientRect();
        const x = box.x + box.width / 2;
        const y = box.y + box.height / 2;
        return [-21, 21].every(dx => [-21, 21].every(dy =>
          el.contains(document.elementFromPoint(x + dx, y + dy))));
      });
      expect(hits).toBe(true);
    }
  });
}
