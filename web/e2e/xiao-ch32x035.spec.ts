import { expect, test } from "@playwright/test";
import { chooseBoard, loadExample, run, uartText } from "./app";

test("XIAO CH32X035 header, buttons and UART sample", async ({ page }) => {
  await page.goto("/?board=pico");
  await chooseBoard(page, "xiao-ch32x035");
  const board = page.locator('[data-board-art="xiao-ch32x035"]');
  await expect(board).toBeVisible();
  await expect(board.locator('use[href="#pad"]')).toHaveCount(14);
  await expect(board.getByText("D6/TX", { exact: true })).toBeVisible();
  await expect(board.getByText("D7/RX", { exact: true })).toBeVisible();
  await loadExample(page, "xiao-ch32x035-blink-uart");
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  await expect(board.getByRole("button", { name: "R", exact: true })).toBeVisible();
  await expect(board.getByRole("button", { name: "B", exact: true })).toBeVisible();
  await run(page);
  await expect(uartText(page)).toHaveValue(/XIAO/);
});
