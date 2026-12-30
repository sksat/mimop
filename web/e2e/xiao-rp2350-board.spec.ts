import { test, expect } from "@playwright/test";

/**
 * UI-10: the XIAO RP2350 used to render nothing at all (the board was
 * hidden from the picker and routed to `null`). These checks pin what
 * must differ from its RP2040 sibling — silkscreen, single user LED,
 * D3 without an ADC channel — in a real browser.
 */
test.describe("XiaoRp2350Board Component", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/component-test/board-xiao-rp2350/");
    await expect(page.getByText("XiaoRp2350Board")).toBeVisible();
  });

  test("renders board SVG", async ({ page }) => {
    await expect(page.locator(".pico-board-svg svg")).toBeVisible();
  });

  test("is tagged as the XIAO RP2350 art, not the RP2040 art", async ({
    page,
  }) => {
    await expect(page.locator('[data-board-art="xiao-rp2350"]')).toBeVisible();
    await expect(page.locator('[data-board-art="xiao-rp2040"]')).toHaveCount(0);
  });

  test("silkscreen reads XIAO-RP2350", async ({ page }) => {
    const svg = page.locator(".pico-board-svg");
    await expect(svg.getByText("Model: XIAO-RP2350")).toBeAttached();
    await expect(svg.getByText("RP2040")).toHaveCount(0);
  });

  test("names the board in the footer badge", async ({ page }) => {
    await expect(page.locator(".board-badge")).toHaveText(
      "Seeed Studio XIAO RP2350",
    );
  });

  test("keeps the 14-pin XIAO header with an ADC-less D3", async ({ page }) => {
    const labels = page.locator(".pico-board-labels");
    await expect(labels).toBeVisible();
    await expect(labels.getByText("D0/A0", { exact: true })).toBeVisible();
    await expect(labels.getByText("D3", { exact: true })).toBeVisible();
    await expect(labels.getByText("D3/A3", { exact: true })).toHaveCount(0);
    await expect(labels.getByText("D10/MOSI", { exact: true })).toBeVisible();
  });

  test("hide/show pinout toggle works", async ({ page }) => {
    await page.getByRole("button", { name: /hide pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).not.toBeVisible();
    await page.getByRole("button", { name: /show pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).toBeVisible();
  });

  test("LED status labels the GP25 user LED", async ({ page }) => {
    await page.getByRole("button", { name: "OFF" }).click();
    await expect(page.locator(".led-status-text")).toContainText(
      "User LED (GP25)",
    );
    await expect(page.locator(".led-status-text")).toContainText("OFF");
  });

  test("LED ON adds the glow, OFF removes it", async ({ page }) => {
    await page.getByRole("button", { name: "ON" }).click();
    await expect(page.locator(".pico-board-svg .xiao-user-led")).toHaveAttribute(
      "style",
      /drop-shadow/,
    );

    await page.getByRole("button", { name: "OFF" }).click();
    await expect(
      page.locator(".pico-board-svg .xiao-user-led"),
    ).not.toHaveAttribute("style", /drop-shadow/);
  });

  test("driving D0 high lights its pin label", async ({ page }) => {
    const d0 = page.locator('[data-pin-label="D0/A0"]');
    await expect(d0).not.toHaveAttribute("data-gpio-active", "true");
    await page.getByRole("button", { name: /^D0 / }).click();
    await expect(d0).toHaveAttribute("data-gpio-active", "true");
  });
});
