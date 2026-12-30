import { chooseBoard, shareMenu, loadExample, uartText } from "./app";
import { existsSync, readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";

const board = "nucleo-h743zi2";

const jack = (page: Page) => page.getByRole("button", { name: /^Ethernet connector/ });

test.beforeEach(async ({ page }) => {
  test.skip(!existsSync("public/firmware/h743-eth-ping.elf") && !process.env.CI, "Build samples with pnpm build:samples");
  await page.goto("/?board=pico");
  await chooseBoard(page, board);
});

async function loadSample(page: Page) {
  await loadExample(page, "h743-eth-ping");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
}

test("Enter toggles the cable twice without moving focus", async ({ page }) => {
  await loadSample(page);
  await jack(page).focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  const plug = page.getByRole("button", { name: "Plug in cable" });
  await expect(plug).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: "Unplug cable" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(plug).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(jack(page)).toBeFocused();
  await page.keyboard.press("Space");
  await expect(page.getByRole("dialog", { name: "Ethernet" })).toBeFocused();
});

async function runToLink(page: Page) {
  await loadSample(page);
  await jack(page).click();
  await page.getByRole("button", { name: "Plug in cable" }).click();
  await expect(jack(page)).toHaveAccessibleName(/link down/);
  await page.getByRole("button", { name: "Run", exact: true }).click();
  const terminal = uartText(page);
  await expect(terminal).toHaveValue(/link up/, { timeout: 15000 });
  await expect(jack(page)).toHaveAccessibleName(/link up at 100 Mbps/);
  await expect(jack(page).locator('[data-lit="true"]')).toHaveCount(2);
  await jack(page).click();
  await expect(page.getByRole("cell", { name: /ARP who-has 192\.168\.1\.1/ }).first()).toBeVisible();
  await expect(page.getByRole("cell", { name: "broadcast" }).first()).toBeVisible();
  return terminal;
}

test("plug, capture ARP and unplug", async ({ page }) => {
  const terminal = await runToLink(page);
  const pending = page.waitForEvent("download");
  await page.getByText("Download .pcap").click();
  const download = await pending;
  expect(download.suggestedFilename()).toBe(`${board}.pcap`);
  const bytes = readFileSync(await download.path());
  expect(bytes.readUInt32LE(0)).toBe(0xa1b23c4d);
  const length = bytes.readUInt32LE(32);
  expect(length).toBeGreaterThanOrEqual(42);
  expect(bytes.length).toBeGreaterThanOrEqual(40 + length);
  expect(bytes.readUInt16BE(52)).toBe(0x0806);
  expect([...bytes.subarray(78, 82)]).toEqual([192, 168, 1, 1]);
  await page.getByRole("button", { name: "Unplug cable" }).click();
  await expect(terminal).toHaveValue(/link down/);
  await expect(jack(page).locator('[data-lit="false"]')).toHaveCount(2);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await chooseBoard(page, "pico");
  await expect(jack(page)).toHaveCount(0);
});

async function pauseWithCapture(page: Page) {
  await runToLink(page);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeVisible();
}

test("only state links restore the cable and neither link restores frames", async ({ page, context, browser }) => {
  await pauseWithCapture(page);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
  for (const state of [false, true]) {
    await shareMenu(page);
    await page.getByRole("checkbox", { name: "Include snapshot" }).setChecked(state);
    await shareMenu(page);
    await page.getByRole("button", { name: "Copy link", exact: true }).click();
    await expect(page.getByRole("status", { name: "Share status" })).toContainText("Link copied");
    const clipboard = () => page.evaluate(() => navigator.clipboard.readText());
    await expect.poll(clipboard).toContain(state ? "#v=2&" : "#v=1&");
    const url = await clipboard();
    const other = await browser.newContext();
    try {
      const opened = await other.newPage();
      await opened.goto(url);
      if (state) await expect(opened.getByRole("status").filter({ hasText: "snapshot at tick" })).toBeVisible();
      await expect(jack(opened)).toHaveAccessibleName(state ? /link up at 100 Mbps/ : /link down/);
      await jack(opened).click();
      await expect(opened.getByRole("button", { name: state ? "Unplug cable" : "Plug in cable" })).toBeEnabled();
      await expect(opened.getByText("0 frames · 0 dropped", { exact: true })).toBeVisible();
    } finally { await other.close(); }
  }
});

test("board RESET keeps the capture and toolbar Reset clears it", async ({ page }) => {
  await pauseWithCapture(page);
  await jack(page).click();
  const count = page.getByText(/^\d+ frames ·/);
  const before = await count.innerText();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "RESET", exact: true }).click();
  await expect(page.getByText(/Recorded inputs \(2\)/)).toBeVisible();
  await jack(page).click();
  await expect(page.getByRole("button", { name: "Unplug cable" })).toBeEnabled();
  await expect(count).toHaveText(before);
  await page.getByRole("button", { name: "Reset", exact: true }).click();
  await jack(page).click();
  await expect(page.getByRole("button", { name: "Plug in cable" })).toBeEnabled();
  await expect(count).toHaveText("0 frames · 0 dropped");
});

test("scenario retains both directions and cable state", async ({ page }) => {
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await page.getByLabel("Example").selectOption("nucleo_eth_udp");
  await page.getByRole("button", { name: "Load firmware sample" }).click();
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 25000 });
  await jack(page).click();
  for (const name of ["from board", "to board"]) await expect(page.getByRole("cell", { name }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Unplug cable" })).toBeEnabled();
  const table = page.getByRole("region", { name: "Recent Ethernet frames" });
  await expect(table.getByRole("columnheader")).toHaveText(["Time (s)", "Direction", "Source", "Destination", "Bytes", "Summary"]);
  const rows = table.locator("tbody tr");
  await expect(rows.first().getByRole("cell").nth(5)).toHaveText("UDP 192.168.1.2:7 → 192.168.1.1:4660 len 4");
  await expect(rows.last().getByRole("cell").nth(2)).toHaveText("02:00:00:00:00:01");
  await expect(rows.last().getByRole("cell").nth(3)).toHaveText("broadcast");
  await expect(table.getByRole("cell", { name: /:4000 → .*:4001 len 6$/ })).toHaveCount(3);
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole("button", { name: "Board", exact: true }).click();
  await jack(page).click();
  await expect(table).toBeVisible();
  await page.getByRole("button", { name: "Unplug cable" }).click();
  await expect(page.getByRole("button", { name: "Plug in cable" })).toBeEnabled();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
});
