import { expect, test } from "@playwright/test";
import { chooseBoard, loadExample, pause, run, shareMenu, uartText } from "./app";

for (const board of ["nrf52840-dk", "xiao-nrf52840"]) {
  test(`${board} blinks, prints defmt over RTT and resumes a shared snapshot`, async ({ page, context }) => {
    await page.goto("/?board=pico");
    await chooseBoard(page, board);
    const art = page.locator(`[data-board-art="${board}"]`);
    await expect(art).toBeVisible();
    await expect(page.locator(".terminal-ports")).toHaveText("UART0UART1USB");
    await loadExample(page, `embassy-${board}-blink`);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await run(page);
    await page.getByRole("button", { name: "defmt", exact: true }).click();
    await expect(uartText(page, "defmt")).toHaveValue(/led on!/);
    const led = art.locator(".led-status-text").first();
    await expect(led).toContainText("ON");
    await expect(led).toContainText("OFF");
    await pause(page);
    await expect(page.getByRole("button", { name: "Run", exact: true })).toBeVisible();
    const clock = page.locator(".tick-display .tick-value").first();
    const tick = (await clock.innerText()).trim();
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
    await shareMenu(page);
    await page.getByRole("checkbox", { name: "Include snapshot" }).check();
    await shareMenu(page);
    await page.getByRole("button", { name: "Copy link", exact: true }).click();
    await expect(page.getByRole("status", { name: "Share status" })).toContainText("Link copied");
    const link = await page.evaluate(() => navigator.clipboard.readText());
    await page.goto("about:blank");
    await page.goto(link);
    await expect(page.getByRole("status").filter({ hasText: "snapshot at tick" })).toBeVisible();
    await expect(art).toBeVisible();
    await expect(clock).toHaveText(tick);
    await run(page);
    await expect(clock).not.toHaveText(tick);
  });
}

test("DK Button 1 lights LED1 while pressed", async ({ page }) => {
  await page.goto("/?board=nrf52840-dk");
  await loadExample(page, "embassy-nrf52840-dk-button");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await run(page);
  const first = page.locator(".led-status-text").first();
  await expect(first).toHaveText("LED1: OFF");
  await page.getByRole("button", { name: /^B1 / }).hover();
  await page.mouse.down();
  await expect(first).toHaveText("LED1: ON");
  await page.mouse.up();
  await expect(first).toHaveText("LED1: OFF");
});

test("Dongle UART sample writes to the emulator terminal", async ({ page }) => {
  await page.goto("/?board=nrf52840-dongle");
  await loadExample(page, "nrf52840-dongle-uart");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await run(page);
  await expect(uartText(page)).toHaveValue(/Hello from Dongle!/, { timeout: 15000 });
});
