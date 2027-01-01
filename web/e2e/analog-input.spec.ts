import { chooseBoard, firmwareMenu, shareMenu, uartText, showLine } from "./app";
import { expect, test, type Page } from "@playwright/test";

async function loadS3(page: Page) {
  await page.goto("/?board=pico");
  await chooseBoard(page, "pico");
  await firmwareMenu(page);
  await page.getByRole("button", { name: /ADC and UART/i }).click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
}

async function setAdc0(page: Page, millivolts: string) {
  await page.locator('[data-pin-label="GP26"]').click();
  const field = page.getByRole("spinbutton", { name: "ADC0 (GP26) mV" });
  await field.fill(millivolts);
  await field.press("Tab");
}

test("Pico analog input drives firmware and exports recorded scenario", async ({ page }) => {
  await loadS3(page);
  await setAdc0(page, "2500");
  await expect(page.locator('[data-pin-label="GP26"] .board-adc-badge')).toHaveText("2.5 V");
  await page.getByText(/Recorded inputs \(1\)/).click();
  await expect(page.getByText("ADC0 (GP26) 2.500 V")).toBeVisible();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await showLine(page);
  const rx = page.getByRole("textbox", { name: "Send to UART0" });
  const output = uartText(page);
  await rx.fill("READ");
  await rx.press("Enter");
  await expect(output).toHaveValue(/TEMP OK/);
  await setAdc0(page, "500");
  await expect(page.locator('[data-pin-label="GP26"] .board-adc-badge')).toHaveText("0.5 V");
  await rx.fill("READ");
  await rx.press("Enter");
  await expect(output).toHaveValue(/TEMP OK[\s\S]*TEMP LOW/);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.getByText(/Recorded inputs/).click();
  await page.getByRole("button", { name: "Open as scenario" }).click();
  await expect(page.locator(".monaco-editor")).toContainText("s.adc(0).setMillivolts(2500)");
});

test("range slider commits pointer and keyboard gestures", async ({ page }) => {
  await loadS3(page);
  await page.locator('[data-pin-label="GP26"]').click();
  const slider = page.getByRole("slider", { name: "ADC0 (GP26) voltage" });
  // page.mouse uses viewport coordinates, so the panel below the board must be on screen.
  await slider.scrollIntoViewIfNeeded();
  const box = await slider.boundingBox();
  expect(box).not.toBeNull();
  if (!box) return;
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width * 0.3, y);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.75, y, { steps: 4 });
  await page.mouse.up();
  await expect(page.locator('[data-pin-label="GP26"] .board-adc-badge')).toHaveText(/^2\.\d{1,3} V$/);
  await expect(page.locator(".analog-input-row .analog-applied").first()).toHaveText(/2\.\d{3} V/);
  await expect(page.getByText(/Recorded inputs \(1\)/)).toBeVisible();
  await slider.focus();
  await slider.press("End");
  await expect(page.locator('[data-pin-label="GP26"] .board-adc-badge')).toHaveText("3.3 V");
  await expect(page.locator(".analog-input-row .analog-applied").first()).toHaveText("3.300 V");
  await slider.press("Home");
  await expect(page.locator(".analog-input-row .analog-applied").first()).toHaveText("0.000 V");
  await slider.press("ArrowRight");
  await expect(page.locator(".analog-input-row .analog-applied").first()).toHaveText("0.001 V");
  await expect(page.getByText(/Recorded inputs \(4\)/)).toBeVisible();
});

test("shared sample restores analog level at tick zero", async ({ page, context, browser }) => {
  await loadS3(page);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
  await setAdc0(page, "2500");
  await expect(page.locator('[data-pin-label="GP26"] .board-adc-badge')).toHaveText("2.5 V");
  await shareMenu(page);
  await page.getByRole("button", { name: "Copy link", exact: true }).click();
  const url = await page.evaluate(() => navigator.clipboard.readText());
  const openedContext = await browser.newContext();
  try {
    const opened = await openedContext.newPage();
    await opened.goto(url);
    await expect(opened.getByRole("status").filter({ hasText: "Opened from a shared link" })).toContainText("Analog inputs applied: ADC0 (GP26) 2.500 V");
    await expect(opened.locator('[data-pin-label="GP26"] .board-adc-badge')).toHaveText("2.5 V");
    await opened.locator('[data-pin-label="GP26"]').click();
    await expect(opened.getByRole("spinbutton", { name: "ADC0 (GP26) mV" })).toHaveValue("2500");
    await opened.getByText(/Recorded inputs \(1\)/).click();
    const first = opened.getByRole("table").locator("tbody tr").first();
    await expect(first.locator("td").first()).toHaveText("0");
    await expect(first.locator("td").nth(2)).toHaveText("ADC0 (GP26) 2.500 V");
  } finally {
    await openedContext.close();
  }
});

test("UNO, Nano, Pico 2 and XIAO RP2350 expose their analog channels", async ({ page }) => {
  for (const [board, sample, first, labels] of [
    ["arduino-uno", "blink", 8, ["A0","A1","A2","A3","A4","A5"]],
    ["arduino-nano", "blink", 8, ["A0","A1","A2","A3","A4","A5"]],
    ["pico2", "blink", 26, ["ADC0 (GP26)", "ADC1 (GP27)", "ADC2 (GP28)", "ADC3 (VSYS/3)"]],
    ["xiao-rp2350", "blink", 26, ["A0 (D0)", "A1 (D1)", "A2 (D2)"]],
  ] as const) {
    await page.goto("/?board=" + board);
    await firmwareMenu(page);
    await page.getByRole("button", { name: new RegExp(sample, "i") }).first().click();
    await page.locator(`[data-gpio="${first}"][aria-disabled=false]`).first().click();
    for (const [i,label] of labels.entries()) {
      await page.getByLabel("Pin", { exact: true }).selectOption(String(first + i));
      await expect(page.getByRole("spinbutton", { name: label + " mV" })).toBeVisible();
    }
  }
});

test.describe("phone viewport", () => {
  test.use({ viewport: { width: 390, height: 844 } });
  test("analog controls fit without horizontal scrolling", async ({ page }) => {
    await loadS3(page);
    await page.locator('[data-pin-label="GP26"]').click();
    await expect(page.getByRole("spinbutton", { name: "ADC0 (GP26) mV" })).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  });
});
