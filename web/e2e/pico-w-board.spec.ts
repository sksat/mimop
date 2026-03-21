import { test, expect } from "@playwright/test";

test.describe("PicoWBoard Component", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/component-test/board-rp-pico-w/");
    await expect(page.getByText("PicoWBoard")).toBeVisible();
  });

  test("renders board SVG", async ({ page }) => {
    const svg = page.locator(".pico-board-svg svg");
    await expect(svg).toBeVisible();
  });

  test("shows WiFi badge", async ({ page }) => {
    await expect(page.getByText(/CYW43439/)).toBeVisible();
  });

  test("WiFi badge stays visible when labels toggled off", async ({ page }) => {
    await page
      .getByRole("button", { name: /hide pin labels/i })
      .click();
    await expect(page.getByText(/CYW43439/)).toBeVisible();
  });

  test("shows WL_GPIO0 LED label (not GPIO25)", async ({ page }) => {
    await page
      .getByRole("button", { name: "OFF" })
      .click();
    await expect(page.locator(".led-status-text")).toContainText("WL_GPIO0 LED");
    await expect(page.locator(".led-status-text")).not.toContainText("GPIO25");
  });

  test("LED ON state shows glow effect", async ({ page }) => {
    await page
      .getByRole("button", { name: "ON" })
      .click();
    await expect(page.locator(".led-status-text")).toContainText("ON");

    const ledCircle = page.locator(".pico-board-svg .cls-20");
    await expect(ledCircle).toHaveAttribute("style", /drop-shadow/);
  });

  test("LED OFF state has no glow", async ({ page }) => {
    await page
      .getByRole("button", { name: "OFF" })
      .click();

    const ledCircle = page.locator(".pico-board-svg .cls-20");
    const style = await ledCircle.getAttribute("style");
    expect(style).toBeNull();
  });

  test("has same pin labels as Pico (identical header)", async ({ page }) => {
    await expect(page.locator(".pico-board-labels text").getByText("GP0", { exact: true })).toBeVisible();
    await expect(page.locator(".pico-board-labels text").getByText("GP15", { exact: true })).toBeVisible();
    await expect(page.locator(".pico-board-labels text").getByText("VBUS", { exact: true })).toBeVisible();
    await expect(page.locator(".pico-board-labels text").getByText("GP16", { exact: true })).toBeVisible();
    // Pico W SWD through-holes are internal, not on the board edge
    await expect(page.locator(".pico-board-labels").getByText("SWCLK")).not.toBeVisible();
  });
});
