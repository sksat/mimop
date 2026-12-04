import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const manifestPath = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../public/firmware/manifest.json",
);
const available = existsSync(manifestPath);
test.skip(
  !available && !process.env.CI,
  "Build samples with pnpm build:samples to run this spec",
);

interface SampleEntry {
  id: string;
  boards: string[];
  title: string;
}

const samples: SampleEntry[] = available
  ? (JSON.parse(await readFile(manifestPath, "utf8")).samples as SampleEntry[])
  : [];
const boardNames: Record<string, string> = {
  pico: "Raspberry Pi Pico",
  "xiao-rp2040": "Seeeduino XIAO RP2040",
  pico2: "Raspberry Pi Pico 2",
  "xiao-rp2350": "Seeeduino XIAO RP2350",
  "arduino-uno": "Arduino UNO",
};

for (const board of [
  "pico",
  "xiao-rp2040",
  "pico2",
  "xiao-rp2350",
  "arduino-uno",
]) {
  for (const sample of samples.filter((entry) =>
    entry.boards.includes(board),
  )) {
    test(`${board}: ${sample.id}`, async ({ page }) => {
      await page.goto("/");
      await page.getByLabel("Select board").selectOption(board);
      const status = page.locator(".status-bar").getByRole("status");
      await expect(page.locator(".status-bar")).toContainText(
        `Board: ${boardNames[board]}`,
      );
      await expect(status).toHaveText("No firmware");
      await page.getByRole("button", { name: sample.title }).click();
      await expect(status).toHaveText("Ready");
      await page.getByRole("button", { name: "Run" }).click();

      if (sample.id.endsWith("blink")) {
        if (board === "xiao-rp2040") {
          await expect(page.locator(".xiao-led-indicator")).toHaveCount(3);
          await expect(
            page.locator(".xiao-led-indicator").filter({ hasText: "B" }),
          ).toHaveAttribute("style", /text-shadow: (?!none)/, {
            timeout: 15000,
          });
        } else if (board === "arduino-uno") {
          await expect(page.getByText(/D13 LED ON/)).toBeVisible({
            timeout: 15000,
          });
        } else {
          const led = page.locator(".led-status-text");
          await expect(led).toContainText(/\bON\b/, { timeout: 15000 });
          if (sample.id === "rp2040-blink") {
            await expect(led).toContainText(/\bOFF\b/, { timeout: 15000 });
          }
        }
      } else {
        const expected = sample.id === "rp2040-uart-echo"
          ? /port0 ready/
          : sample.id === "rp2350-uart-hi"
            ? /hi/
            : /Hello/;
        await expect(
          page.getByRole("textbox", { name: "UART0 Output (output)" }),
        ).toHaveValue(expected, { timeout: 15000 });
        if (sample.id === "rp2040-uart-echo") {
          await expect(
            page.getByRole("textbox", { name: "UART1 Output (output)" }),
          ).toHaveValue(/port1 ready/, { timeout: 15000 });
        }
      }

      await page.getByRole("button", { name: "Reset" }).click();
      await expect(status).toHaveText("Ready");
      await expect(page.getByText("0 ticks")).toBeVisible();
      await expect(page.locator(".elf-file-name")).toHaveText(
        `${sample.id}.elf`,
      );
      await expect(
        page.getByRole("textbox", { name: "UART0 Output (output)" }),
      ).toHaveValue("");
    });
  }
}
