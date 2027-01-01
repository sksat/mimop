import { uartText } from "./app";
import { execFileSync, spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { test, expect } from "@playwright/test";

for (const [env, name] of [
  ["MIMOP_PANEL", "Panel"],
  ["MIMOP_PLAIN", "panel"],
]) {
  test("custom board " + env, async ({ page }, info) => {
    const binary = process.env[env];
    test.skip(!binary, "Set " + env + " to the custom-board binary");
    const elf = info.outputPath("hello.elf");
    execFileSync(
      "arm-none-eabi-gcc",
      ["-mcpu=cortex-m4", "-mthumb", "-nostdlib", "-Tf411.ld", "hello.s", "-o", elf],
      { cwd: "../board/nucleo-f411re/tests/firmware" },
    );
    const child = spawn(binary!, [
      "run",
      elf,
      "--board",
      "panel",
      "--web",
      "--web-root",
      "dist",
      "--timeout",
      "45s",
    ]);
    try {
      const errors: Error[] = [];
      page.on("pageerror", (error) => errors.push(error));
      for await (const line of createInterface({ input: child.stderr })) {
        if (!line.startsWith("Open ")) continue;
        await page.goto(line.slice(5));
        await expect(uartText(page)).toHaveValue(/Hello, Nucleo!/);
        const drawing = page.locator('.workbench-sidebar svg[aria-label="' + name + '"]');
        await expect(drawing.getByRole("button", { name: /B1/ })).toBeVisible();
        await expect(
          page.getByText(name === "panel" ? "UART0" : "Console", { exact: true }).first(),
        ).toBeVisible();
        await drawing.getByRole("button", { name: /PA1:/ }).press("Enter");
        const drive = page.getByRole("switch", { name: "Drive high" });
        await drive.click();
        await expect(drive).toBeChecked();
        await page.reload();
        await expect(drawing.getByRole("button", { name: /PA1: driven high/ })).toBeVisible();
        expect(errors).toEqual([]);
        return;
      }
      throw Error("No native URL");
    } finally {
      child.kill();
    }
  });
}
