import { chooseBoard, loadExample, run } from "./app";
import { expect, test } from "@playwright/test";

const SECOND_VIEW = { "nucleo-f411re": "Show Arduino", "nucleo-g071rb": "Show Arduino", "nucleo-h743zi2": "Show morpho" };
const BOARDS = ["pico", "pico2", "xiao-rp2040", "xiao-rp2350", "arduino-uno", "nucleo-f411re", "nucleo-g071rb", "blue-pill", "nucleo-h743zi2"];

for (const [device, width, common, smallest] of [["desktop", 1440, 11, 9], ["tablet", 820, 9, 8], ["phone", 390, 9.5, 7.5]] as const) {
  test(`pin names are readable on a ${device}`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/?board=pico");
    for (const board of BOARDS) {
      await chooseBoard(page, board);
      const names = page.locator("[data-pin-name]");
      await expect(names.first()).toBeVisible();
      const sizes = await names.evaluateAll((texts) => texts.map((text) => {
        const scale = (text as SVGGraphicsElement).getScreenCTM()!;
        return parseFloat(getComputedStyle(text).fontSize) * Math.hypot(scale.a, scale.b);
      }).sort((a, b) => a - b));
      expect(sizes[Math.floor(sizes.length / 2)], `${board} usual size`).toBeGreaterThanOrEqual(common);
      // Only names too long for their box may be smaller.
      expect(sizes[0], `${board} smallest size`).toBeGreaterThanOrEqual(smallest);
    }
  });
}

test("pin names stay inside their boxes", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/?board=pico");
  for (const board of BOARDS) {
    await chooseBoard(page, board);
    const names = page.locator("[data-pin-name]");
    await expect(names.first()).toBeVisible();
    const outside = () => names.evaluateAll((texts) => texts.filter((text) => {
      const box = text.parentElement!.querySelector("rect")!.getBoundingClientRect();
      const own = text.getBoundingClientRect();
      return own.left < box.left - 0.5 || own.right > box.right + 0.5;
    }).map((text) => text.textContent));
    expect(await outside(), board).toEqual([]);
    if (board in SECOND_VIEW) {
      await page.getByRole("button", { name: SECOND_VIEW[board as keyof typeof SECOND_VIEW] }).click();
      expect(await outside(), `${board} second header set`).toEqual([]);
    }
  }
});

for (const [board, sample, width, height] of [
  ["nucleo-h743zi2", "h743-blink", 1024, 768],
  ["nucleo-h743zi2", "h743-blink", 1440, 900],
  ["nucleo-f411re", "nucleo-uart-irq", 1440, 900],
  ["pico", "rp2040-blink", 340, 844],
  ["pico", "rp2040-blink", 390, 844],
  ["pico", "rp2040-blink", 560, 844],
  ["pico", "rp2040-blink", 900, 844],
] as const) {
  test(`${board} controls stay clear of Add component and the board at ${width}×${height}`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto(`/?board=${board}`);
    await loadExample(page, sample);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await run(page);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
    const add = (await page.getByRole("button", { name: "Add component" }).boundingBox())!;
    const art = (await page.locator(".pico-board-svg-wrapper").boundingBox())!;
    expect(art.y + art.height).toBeLessThanOrEqual(add.y);
    await expect(page.getByRole("button", { name: "Fit", exact: true })).toBeVisible();
    for (const button of await page.locator(".board-zoom button:visible").all()) {
      await expect(button).toBeInViewport({ ratio: 1 });
      const box = (await button.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(add.x + add.width);
      expect(art.y + art.height).toBeLessThanOrEqual(box.y);
    }
  });
}

test("board controls never cover Add component at any window width", async ({ page }) => {
  for (const board of ["nucleo-h743zi2", "nucleo-f411re", "pico"]) {
    await page.goto(`/?board=${board}`);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("No firmware");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("button", { name: "Fit", exact: true })).toBeVisible();
    for (const width of [360, 390, 510, 540, 600, 899, 900, 950, 1024, 1100, 1140, 1200, 1440]) {
      await page.setViewportSize({ width, height: 800 });
      await expect.poll(() => page.evaluate(() => {
        const box = (selector: string) => document.querySelector(selector)!.getBoundingClientRect();
        return Math.min(box(".board-zoom").left - box(".connect").right, box(".connect").left - box(".board-surface").left);
      }), { message: `${board} at ${width}` }).toBeGreaterThanOrEqual(0);
    }
  }
});
