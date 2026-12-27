import { existsSync, readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";

const board = "nucleo-h743zi2";

test.beforeEach(async ({ page }) => {
  test.skip(!existsSync("public/firmware/h743-eth-ping.elf") && !process.env.CI, "Build samples with pnpm build:samples");
  await page.goto("/");
  await page.getByRole("combobox", { name: "Board", exact: true }).selectOption(board);
});

test("plug, capture ARP and unplug", async ({ page }) => {
  await page.getByRole("combobox", { name: "Try a sample" }).selectOption("h743-eth-ping");
  await page.getByRole("button", { name: "Load sample" }).click();
  await page.getByText("Ethernet", { exact: true }).click();
  await page.getByRole("button", { name: "Plug in cable" }).click();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  const terminal = page.getByLabel("UART0 Output (output)");
  await expect(terminal).toHaveValue(/link up/, { timeout: 15000 });
  await expect(page.getByRole("cell", { name: /ARP who-has 192\.168\.1\.1/ }).first()).toBeVisible();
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
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.getByRole("combobox", { name: "Board", exact: true }).selectOption("pico");
  await expect(page.locator('details[aria-label="Ethernet"]')).toHaveCount(0);
});

test("scenario retains both directions and cable state", async ({ page }) => {
  await page.getByRole("button", { name: /Scenarios/ }).click();
  await page.getByLabel("Example").selectOption("nucleo_eth_udp");
  await page.getByRole("button", { name: "Load firmware sample" }).click();
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 25000 });
  await page.getByText("Ethernet", { exact: true }).click();
  for (const name of ["from board", "to board"]) await expect(page.getByRole("cell", { name }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Unplug cable" })).toBeEnabled();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole("region", { name: "Recent Ethernet frames" }).scrollIntoViewIfNeeded();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
});
