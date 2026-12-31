import { execFileSync, spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { test, expect } from "@playwright/test";
import { uartText } from "./app";

test("native reset button repeats the UART banner", async ({ page }, info) => {
  test.skip(!process.env.MIMOP_NATIVE, "Set MIMOP_NATIVE to the mimop executable");
  const elf = info.outputPath("echo.elf");
  execFileSync("arm-none-eabi-gcc", [
    "-mcpu=cortex-m0plus", "-mthumb", "-nostdlib", "-ffreestanding", "-Os",
    "-Tminimal.ld", "uart_dual_echo_startup.s", "uart_dual_echo.c", "-o", elf,
  ], { cwd: "../soc/rp2040/tests/firmware" });
  const child = spawn(process.env.MIMOP_NATIVE!, [
    "run", elf, "--board", "xiao-rp2040", "--web", "--web-root", "dist", "--timeout", "60s",
  ]);
  try {
    for await (const line of createInterface({ input: child.stderr })) {
      if (!line.startsWith("Open ")) continue;
      const wasm: string[] = [];
      page.on("request", r => { if (r.url().endsWith(".wasm")) wasm.push(r.url()); });
      await page.goto(line.slice(5));
      await expect(uartText(page)).toHaveValue(/port0 ready/);
      expect(new URL(page.url()).hash).toBe("");
      await page.locator(".workbench-sidebar svg").getByRole("button", { name: "RESET", exact: true }).click();
      await expect(uartText(page)).toHaveValue(/port0 ready.*port0 ready/s);
      expect(wasm).toEqual([]);
      return;
    }
    throw Error("No native URL");
  } finally { child.kill(); }
});

test("another project opens while mimop serve runs one", async ({ page }) => {
  test.skip(!process.env.MIMOP_NATIVE, "Set MIMOP_NATIVE to the mimop executable");
  const child = spawn(process.env.MIMOP_NATIVE!, ["serve", "--web-root", "dist"]);
  try {
    for await (const line of createInterface({ input: child.stderr })) {
      if (!line.startsWith("Open ")) continue;
      const state = page.getByRole("status", { name: "Emulator state" });
      const open = async (id: string) => {
        await page.locator("#project-select").click();
        await page.locator(`#project-menu [data-sample-id=${id}]`).click();
      };
      await page.goto(line.slice(5));
      await open("press");
      await expect(state).toHaveText("Ready");
      await page.getByRole("button", { name: "Run", exact: true }).click();
      await expect(state).toHaveText("Running");
      await open("nucleo-eeprom");
      await expect(page.locator("#project-select")).toHaveText(/EEPROM/);
      await expect(state).toHaveText("Ready");
      return;
    }
    throw Error("No native URL");
  } finally { child.kill(); }
});
