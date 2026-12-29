import { expect, test, type Page } from "@playwright/test";

const BOARDS = ["pico", "pico2", "xiao-rp2040", "xiao-rp2350", "arduino-uno", "nucleo-f411re", "nucleo-g071rb", "blue-pill", "nucleo-h743zi2"];

async function selectBoard(page: Page, board: string) {
  await page.getByRole("combobox", { name: "Board", exact: true }).selectOption(board);
}

for (const [device, width, common, smallest] of [["desktop", 1440, 11, 9], ["tablet", 820, 9, 8], ["phone", 390, 9.5, 7.5]] as const) {
  test(`pin names are readable on a ${device}`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    for (const board of BOARDS) {
      await selectBoard(page, board);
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
  await page.goto("/");
  for (const board of BOARDS.filter((name) => name !== "arduino-uno")) {
    await selectBoard(page, board);
    const names = page.locator("[data-pin-name]");
    await expect(names.first()).toBeVisible();
    const outside = await names.evaluateAll((texts) => texts.filter((text) => {
      const box = text.parentElement!.querySelector("rect")!.getBoundingClientRect();
      const own = text.getBoundingClientRect();
      return own.left < box.left - 0.5 || own.right > box.right + 0.5;
    }).map((text) => text.textContent));
    expect(outside, board).toEqual([]);
  }
});
