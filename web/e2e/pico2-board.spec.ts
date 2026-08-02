import { test, expect } from "@playwright/test";

/**
 * UI-9: the Pico 2 used to render the Pico 1 art. These checks pin the
 * two things that must differ (silkscreen board name, chip marking) and
 * the things that must NOT differ (40-pin header, GPIO25 LED glow).
 */
test.describe("Pico2Board Component", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/component-test/board-rp-pico2/");
    await expect(page.getByText("Pico2Board")).toBeVisible();
  });

  test("renders board SVG", async ({ page }) => {
    await expect(page.locator(".pico-board-svg svg")).toBeVisible();
  });

  test("is tagged as the Pico 2 art, not the Pico 1 art", async ({ page }) => {
    await expect(page.locator('[data-board-art="rp-pico2"]')).toBeVisible();
    await expect(page.locator('[data-board-art="rp-pico"]')).toHaveCount(0);
  });

  test("silkscreen reads Raspberry Pi Pico 2", async ({ page }) => {
    await expect(
      page.locator(".pico-board-svg").getByText("Raspberry Pi Pico 2"),
    ).toBeAttached();
  });

  test("chip is marked RP2350", async ({ page }) => {
    await expect(
      page.locator(".pico-board-svg").getByText("RP2350"),
    ).toBeAttached();
    await expect(
      page.locator(".pico-board-svg").getByText("RP2040"),
    ).toHaveCount(0);
  });

  test("keeps the Pico 40-pin header labels", async ({ page }) => {
    const labels = page.locator(".pico-board-labels");
    await expect(labels).toBeVisible();
    await expect(labels.getByText("GP0", { exact: true })).toBeVisible();
    await expect(labels.getByText("GP28", { exact: true })).toBeVisible();
    await expect(labels.getByText("VBUS", { exact: true })).toBeVisible();
    await expect(labels.getByText("SWCLK", { exact: true })).toBeVisible();
  });

  test("hide/show pinout toggle works", async ({ page }) => {
    await page.getByRole("button", { name: /hide pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).not.toBeVisible();
    await page.getByRole("button", { name: /show pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).toBeVisible();
  });

  test("LED status labels the GPIO25 LED", async ({ page }) => {
    await page.getByRole("button", { name: "OFF" }).click();
    await expect(page.locator(".led-status-text")).toContainText("GPIO25 LED");
    await expect(page.locator(".led-status-text")).toContainText("OFF");
  });

  test("LED ON adds the glow, OFF removes it", async ({ page }) => {
    await page.getByRole("button", { name: "ON" }).click();
    const led = page.locator(".pico-board-svg .cls-20");
    await expect(led).toHaveAttribute("style", /drop-shadow/);

    await page.getByRole("button", { name: "OFF" }).click();
    await expect(page.locator(".pico-board-svg .cls-20")).not.toHaveAttribute(
      "style",
      /drop-shadow/,
    );
  });
});
