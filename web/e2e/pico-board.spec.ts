import { test, expect } from "@playwright/test";

test.describe("PicoBoard Component", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/component-test/board-rp-pico/");
    await expect(page.getByText("PicoBoard")).toBeVisible();
  });

  test("renders board SVG", async ({ page }) => {
    const svg = page.locator(".pico-board-svg svg");
    await expect(svg).toBeVisible();
  });

  test("shows pin labels by default", async ({ page }) => {
    const labels = page.locator(".pico-board-labels");
    await expect(labels).toBeVisible();
    await expect(page.getByText("GP0")).toBeVisible();
    await expect(page.getByText("VBUS")).toBeVisible();
    await expect(page.getByText("SWCLK")).toBeVisible();
  });

  test("hide/show pinout toggle works", async ({ page }) => {
    const hideBtn = page.getByRole("button", { name: /hide pin labels/i });
    await expect(hideBtn).toBeVisible();

    await hideBtn.click();

    // Labels should be hidden
    await expect(page.locator(".pico-board-labels")).not.toBeVisible();
    await expect(
      page.getByRole("button", { name: /show pin labels/i }),
    ).toBeVisible();

    // Click again to show
    await page.getByRole("button", { name: /show pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).toBeVisible();
  });

  test("no LED status when ledOn is undefined", async ({ page }) => {
    // Default state is undefined
    await expect(page.getByText("GPIO25 LED:")).not.toBeVisible();
  });

  test("LED OFF state shows status text", async ({ page }) => {
    await page
      .getByRole("button", { name: "OFF" })
      .click();
    await expect(page.getByText("GPIO25 LED:")).toBeVisible();
    // The status text "OFF" within led-status-text
    await expect(page.locator(".led-status-text")).toContainText("OFF");
  });

  test("LED ON state shows glow effect", async ({ page }) => {
    await page
      .getByRole("button", { name: "ON" })
      .click();
    await expect(page.locator(".led-status-text")).toContainText("ON");

    // The LED circle should have inline glow style
    const ledCircle = page.locator(".pico-board-svg .cls-20");
    await expect(ledCircle).toHaveAttribute("style", /fill/);
    await expect(ledCircle).toHaveAttribute("style", /drop-shadow/);
  });

  test("LED OFF state has no glow effect", async ({ page }) => {
    await page
      .getByRole("button", { name: "OFF" })
      .click();

    const ledCircle = page.locator(".pico-board-svg .cls-20");
    // Should NOT have inline style with glow
    const style = await ledCircle.getAttribute("style");
    expect(style).toBeNull();
  });

  test("switching LED ON then OFF removes glow", async ({ page }) => {
    // Turn ON
    await page
      .getByRole("button", { name: "ON" })
      .click();
    const ledCircle = page.locator(".pico-board-svg .cls-20");
    await expect(ledCircle).toHaveAttribute("style", /drop-shadow/);

    // Turn OFF
    await page
      .getByRole("button", { name: "OFF" })
      .click();
    const style = await ledCircle.getAttribute("style");
    expect(style).toBeNull();
  });

  test("all left pin labels are rendered", async ({ page }) => {
    const expectedLabels = [
      "GP0", "GP1", "GP2", "GP3", "GP4", "GP5",
      "GP6", "GP7", "GP8", "GP9", "GP10", "GP11",
      "GP12", "GP13", "GP14", "GP15",
    ];
    for (const label of expectedLabels) {
      await expect(page.locator(".pico-board-labels text").getByText(label, { exact: true })).toBeVisible();
    }
  });

  test("all right pin labels are rendered", async ({ page }) => {
    const expectedLabels = [
      "VBUS", "VSYS", "3V3_EN", "3V3", "ADC_VREF",
      "GP28", "GP27", "GP26", "RUN", "GP22",
      "GP21", "GP20", "GP19", "GP18", "GP17", "GP16",
    ];
    for (const label of expectedLabels) {
      await expect(page.locator(".pico-board-labels text").getByText(label, { exact: true })).toBeVisible();
    }
  });

  test("debug pin labels are rendered", async ({ page }) => {
    await expect(page.locator(".pico-board-labels").getByText("SWCLK")).toBeVisible();
    await expect(page.locator(".pico-board-labels").getByText("SWDIO")).toBeVisible();
  });

  test("pin labels have correct color coding", async ({ page }) => {
    // GPIO pins should have green background
    const gpioRect = page.locator(".pico-board-labels g").first().locator("rect").first();
    await expect(gpioRect).toHaveAttribute("fill", "#80bc49");
    await expect(page.locator(".pico-board-labels g").first().locator("rect").nth(1)).toHaveAttribute("fill", "#cdcccc");
    await expect(page.getByText("SWDIO").locator("..").locator("rect")).toHaveAttribute("fill", "#ea8326");

    // Check GND pin (3rd pin, index 2)
    const gndRect = page.locator(".pico-board-labels g").nth(2).locator("rect").first();
    await expect(gndRect).toHaveAttribute("fill", "#363a44");
  });

  test("LED glow is visually bright", async ({ page }) => {
    await page
      .getByRole("button", { name: "ON" })
      .click();

    // Take screenshot for visual verification
    const board = page.locator(".pico-board-svg-wrapper");
    await expect(board).toBeVisible();

    // Verify the fill color is bright green (brighter than the default #56b039)
    const ledCircle = page.locator(".pico-board-svg .cls-20");
    const style = await ledCircle.getAttribute("style");
    expect(style).toContain("fill:#66ff99");
    // Should have multiple drop-shadow layers for strong glow
    const shadowCount = (style?.match(/drop-shadow/g) ?? []).length;
    expect(shadowCount).toBeGreaterThanOrEqual(4);
  });
});
