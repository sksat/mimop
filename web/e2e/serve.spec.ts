import { test, expect } from "@playwright/test";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { boardButton, chooseBoard, loadExample, openFile, run, showTerminal, uartText } from "./app";

test("native workbench loads firmware and follows control in another tab", async ({ page, context }) => {
  test.skip(!process.env.MIMOP_NATIVE, "Set MIMOP_NATIVE to the debug CLI and build the UI and samples");
  const server = spawn(process.env.MIMOP_NATIVE!, ["serve", "--web-root", "dist", "--board", "blue-pill"]);
  try {
    let url = "";
    for await (const line of createInterface({ input: server.stderr })) {
      if (line.startsWith("Open ")) { url = line.slice(5); break; }
    }
    await page.goto(url);
    await expect(boardButton(page)).toHaveAttribute("data-board", "blue-pill");
    await openFile(page, "public/firmware/bluepill-blink.elf");
    await run(page);
    await showTerminal(page);
    await expect(uartText(page)).toHaveValue(/hello, blue pill/, { timeout: 15000 });
    const second = await context.newPage();
    await second.goto(url);
    await second.getByRole("button", {name:"Take control"}).click();
    await chooseBoard(second, "pico");
    for (const tab of [page,second]) await expect(boardButton(tab)).toHaveAttribute("data-board", "pico");
    await expect(page.getByRole("button", {name:"Take control"})).toBeVisible();
    // A sample project changes the board, the wiring and the firmware at once.
    await loadExample(second, "nucleo-eeprom");
    for (const tab of [page,second]) await expect(boardButton(tab)).toHaveAttribute("data-board", "nucleo-f411re");
    await expect(second.locator("#project-select")).toContainText("I2C EEPROM readback");
    await run(second);
    for (const tab of [page,second]) {
      await showTerminal(tab);
      await expect(uartText(tab)).toHaveValue(/\*/, { timeout: 15000 });
      await expect(tab.locator(".component")).toHaveCount(1);
    }
  } finally {
    server.kill("SIGINT");
  }
});
