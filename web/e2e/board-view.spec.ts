import { test, expect } from "@playwright/test";
import { chooseBoard, loadExample } from "./app";

for (const [board, sample, pinName, reset] of [
  ["pico", "rp2040-blink", "GP3", "RUN (reset)"],
  ["nucleo-f411re", "nucleo-uart-irq", "PA5", "RESET"],
]) {
  test(`${board} zoom, pan and restore`, async ({ page }) => {
    await page.setViewportSize({ width: 1600, height: 950 });
    await page.goto(`/?board=${board}`);
    await loadExample(page, sample);
    const pin = page.locator(`[data-pin-label*="${pinName}"][aria-disabled=false]`).first();
    await expect(pin).toBeVisible();
    const art = page.locator(".pico-board-svg-wrapper");
    const transform = () => art.evaluate(el => (el as HTMLElement).style.transform);
    const initial = await transform();
    await pin.hover();
    const scale = async () => parseInt(await page.locator(".board-scale").innerText());
    const fitted = await scale();
    const status = page.locator(".board-status");
    const gap = async () => (await status.boundingBox())!.y - (await art.boundingBox())!.y - (await art.boundingBox())!.height;
    const attached = await gap();
    await page.mouse.wheel(0, -70);
    await expect.poll(scale).toBeGreaterThan(fitted);
    await expect.poll(transform).not.toEqual(initial);
    const zoom = await transform();
    const box = (await pin.boundingBox())!;
    await page.mouse.move(box.x + 5, box.y + 5);
    await page.mouse.down();
    await page.mouse.move(box.x + 23, box.y + 18, { steps: 4 });
    await page.mouse.up();
    await expect.poll(transform).not.toEqual(zoom);
    expect(await gap()).toBeCloseTo(attached, 0);
    await expect(pin).toHaveAttribute("aria-label", /released/);
    await expect(page.getByRole("dialog")).toHaveCount(0);
    // The browser rounds the height of the label with the scale, so measure the box around it.
    const pinSize = async () => (await pin.locator("rect").first().boundingBox())!.height;
    const sizeBefore = await pinSize();
    await page.setViewportSize({ width: 1280, height: 720 });
    await expect.poll(pinSize).toBeCloseTo(sizeBefore, 0);
    await page.setViewportSize({ width: 1600, height: 950 });
    await pin.click();
    const panel = page.getByRole("dialog");
    await expect(panel).toBeInViewport({ ratio: 1 });
    const before = (await panel.boundingBox())!.y;
    await page.locator(".board-scroll").press("ArrowUp");
    await expect.poll(async () => (await panel.boundingBox())!.y).toBeLessThan(before);
    await page.getByRole("switch", { name: "Drive high" }).click();
    await page.keyboard.press("Escape");
    await expect(pin).toHaveAttribute("aria-label", /driven high/);
    await page.getByRole("button", { name: reset, exact: true }).click();
    await expect(page.getByText(/Recorded inputs \(2\)/)).toBeVisible();
    const saved = await transform();
    await chooseBoard(page, board === "pico" ? "nucleo-f411re" : "pico");
    await chooseBoard(page, board);
    await expect.poll(transform).toBe(saved);
    await page.locator(".board-scale").click();
    await expect(page.locator(".board-scale")).toHaveText("100%");
    await page.getByRole("button", { name: "Fit", exact: true }).click();
    await expect.poll(transform).toBe(initial);
  });
}

test("two finger pinch on a phone", async ({ browser }) => {
  const page = await browser.newPage({ hasTouch: true, viewport: { width: 390, height: 844 } });
  await page.goto("/?board=pico");
  const surface = page.locator(".workbench:not([inert]) .board-scroll");
  const box = (await surface.boundingBox())!;
  const client = await page.context().newCDPSession(page);
  const scale = () => page.locator(".board-scale").innerText();
  const before = await scale();
  for (const distance of [25, 40, 55]) {
    await client.send("Input.dispatchTouchEvent", { type: distance === 25 ? "touchStart" : "touchMove",
      touchPoints: [-1, 1].map((sign, id) => ({ id, x: box.x + box.width / 2 + sign * distance, y: box.y + box.height / 2 })) });
  }
  await client.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await expect.poll(scale).not.toBe(before);
  await page.close();
});
