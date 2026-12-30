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
  for (const board of BOARDS.filter((name) => name !== "arduino-uno")) {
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

for (const [board, width, height] of [["nucleo-h743zi2", 1024, 768], ["pico", 390, 844]] as const) {
  test(`Connect stays outside the ${board} board and its controls`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto(`/?board=${board}`);
    await expect(page.locator('.workbench:not([inert]) :is(.board-reset, .board-switch[aria-label="RESET"])')).toBeVisible();
    const connect = await page.getByRole("button", { name: "Connect something" }).boundingBox();
    const scroll = page.locator(".board-scroll");
    const viewport = await scroll.boundingBox();
    expect(viewport!.y + viewport!.height).toBeLessThanOrEqual(connect!.y);
    await scroll.evaluate(el => { el.scrollTop = el.scrollHeight; });
    for (const selector of [".pico-board-svg-wrapper", ':is(.board-reset, .board-switch[aria-label="RESET"])', ".pico-label-toggle:last-child"]) {
      const box = await page.locator(selector).boundingBox();
      expect(box!.y + box!.height).toBeLessThanOrEqual(connect!.y);
    }
  });
}

for (const [board, sample, width, height] of [
  ["nucleo-f411re", "nucleo-uart-irq", 1440, 900],
  ["nucleo-h743zi2", "h743-blink", 1440, 900],
  ["pico", "rp2040-blink", 390, 844],
] as const) {
  test(`${board} controls fit above Connect while running at ${width}×${height}`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto(`/?board=${board}`);
    await loadExample(page, sample);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await run(page);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
    const connect = (await page.getByRole("button", { name: "Connect something" }).boundingBox())!;
    const controls = page.locator(".pico-board-footer button");
    await expect(controls.last()).toBeVisible();
    for (const button of await controls.all()) {
      await expect(button).toBeInViewport({ ratio: 1 });
      const box = (await button.boundingBox())!;
      expect(box.y + box.height).toBeLessThanOrEqual(connect.y);
    }
  });
}
