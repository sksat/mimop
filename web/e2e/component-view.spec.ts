import { expect, test } from "@playwright/test";

test("renders each board and reports pins and momentary switches", async ({ page }) => {
  await page.goto("/packages/component-view/demo/");
  const ids = [
    "pico", "pico2", "pico-w", "xiao-rp2040", "xiao-rp2350", "xiao-ch32x035", "xiao-nrf52840",
    "nrf52840-dk", "nrf52840-dongle", "arduino-uno", "arduino-nano", "nucleo-f411re", "nucleo-f446re", "nucleo-l476rg",
    "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi", "blue-pill",
  ];
  await expect(page.locator("article")).toHaveCount(ids.length);
  for (const id of ids) {
    await expect(page.locator(`#${id} .pico-board-svg svg`).first()).toBeVisible();
  }
  const last = page.getByLabel("Last input");
  const pin = page.locator('#pico [data-gpio="2"]');
  await pin.click();
  await expect(last).toHaveText("pico · GP2");
  const button = page.locator("#nucleo-f411re").getByRole("button", { name: /B1 \(user/ });
  await button.focus();
  await page.keyboard.down("Enter");
  await expect(last).toHaveText("nucleo-f411re · B1 down");
  await page.keyboard.up("Enter");
  await expect(last).toHaveText("nucleo-f411re · B1 up");
  await page.getByRole("button", { name: "Stick left" }).click();
  await expect(last).toHaveText("Stick · left up");
  await page.getByRole("button", { name: "Fire pin" }).click();
  await expect(last).toHaveText("Fire · pin up");
  await page.getByRole("checkbox", { name: "Inputs" }).uncheck();
  await expect(button).toBeDisabled();
  await expect(pin).toBeDisabled();
  await page.getByLabel("LEDs").uncheck();
  await expect(page.getByLabel("Status LED")).toHaveText("off");
  await page.getByLabel("Dark").check();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});
