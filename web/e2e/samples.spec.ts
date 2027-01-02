import { boardButton, chooseBoard, firmwareMenu, showTerminal, loadExample, uartText, showLine, terminalScreen } from "./app";
import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import { catalogue } from "./catalogue";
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
  file: string;
}

const samples: SampleEntry[] = available
  ? catalogue(manifestPath)
  : [];
if (process.env.CI || available) {
  test("sample manifest exists", () => {
    expect(available).toBe(true);
    expect(samples.length).toBeGreaterThan(0);
  });
}

if (samples.length > 0) {
  test("blocks file actions and page drops during a sample fetch", async ({ page }) => {
    const sample = samples.find(({ id }) => id === "rp2040-blink")!;
    let releaseFetch = () => {};
    let markFetchStarted = () => {};
    const fetchStarted = new Promise<void>((resolve) => {
      markFetchStarted = resolve;
    });
    const fetchReleased = new Promise<void>((resolve) => {
      releaseFetch = resolve;
    });
    await page.route(`**/firmware/${sample.file}`, async (route) => {
      markFetchStarted();
      await fetchReleased;
      await route.continue();
    });
    await page.goto("/?board=pico");
    await chooseBoard(page, sample.boards[0]);
    await loadExample(page, sample.id);
    await fetchStarted;
    await firmwareMenu(page);
    await expect(page.getByRole("button", { name: "Open file…" }))
      .toHaveAttribute("aria-disabled", "true");
    await expect(page.locator("#firmware-menu .elf-sample-row").first()).toBeVisible();
    await expect(page.locator('.elf-sample-row:not([aria-disabled="true"])')).toHaveCount(0);
    await page.evaluate(() => {
      const transfer = new DataTransfer();
      transfer.items.add(new File(["drop"], "dropped.elf"));
      window.dispatchEvent(new DragEvent("drop", { dataTransfer: transfer }));
    });
    await expect(
      page.getByRole("status").filter({
        hasText: "Wait for firmware to finish loading",
      }),
    ).toBeVisible();
    releaseFetch();
    await expect(page.getByRole("status", { name: "Emulator state" }))
      .toHaveText("Ready");
  });
}
for (const board of [
  "pico",
  "xiao-rp2040",
  "pico2",
  "xiao-rp2350",
  "arduino-uno",
  "nucleo-f411re",
  "nucleo-f446re",
  "nucleo-l476rg",
  "nucleo-g071rb",
  "nucleo-h743zi2",
  "nucleo-h753zi",
  "blue-pill",
]) {
  // project.spec.ts plays the game, which prints nothing on a UART.
  for (const sample of samples.filter((entry) =>
    entry.boards.includes(board) && entry.id !== "dma-cpu-gamepico",
  )) {
    test(`${board}: ${sample.id}`, async ({ page }) => {
      await page.goto("/?board=pico");
      await chooseBoard(page, board);
      await page.locator(".workbench:not([inert])").waitFor();
      const status = page.getByRole("status", { name: "Emulator state" });
      await expect(boardButton(page)).toHaveAttribute("data-board", board);
      await expect(status).toHaveText("No firmware");
      await loadExample(page, sample.id);
      await expect(status).toHaveText("Ready");
      await page.getByRole("button", { name: "Run", exact: true }).click();

      if (sample.id.endsWith("-usb-serial")) {
        await showTerminal(page);
        const socket = page.locator(".usb-socket");
        await expect(socket).toHaveAccessibleName("Connect USB");
        await socket.click();
        await expect(socket).toHaveAccessibleName("Disconnect USB");
        await expect(page.getByRole("button", {name:"USB", exact:true})).toHaveAttribute("aria-pressed", "true", {timeout:15000});
        await page.getByRole("button", {name:"Send line"}).click();
        const input = page.getByLabel("Send to USB");
        await input.fill("hello USB");
        await input.press("Enter");
        await expect(page.getByLabel("USB output")).toHaveValue("hello USB\n");
        await socket.press("Enter");
        await expect(page.getByText(/USB is not connected/)).toBeVisible();
      } else if (sample.id.endsWith("blink")) {
        if (board.startsWith("nucleo-") || sample.id.startsWith("embassy-")) {
          if (!sample.id.startsWith("embassy-")) {
            const banner = sample.id === "h743-blink" ? /clock400/
              : sample.id === "g071-blink" ? /Hello from G071/ : /Hello, Nucleo!/;
            await expect(uartText(page)).toHaveValue(banner, { timeout: 15000 });
          }
          const led = page.locator(".led-status-text").first();
          await expect(led).toContainText(/\bON\b/, { timeout: 15000 });
          await expect(led).toContainText(/\bOFF\b/, { timeout: 15000 });
        } else if (board === "xiao-rp2040") {
          await expect(page.locator(".xiao-led-indicator")).toHaveCount(3);
          await expect(
            page.locator(".xiao-led-indicator").filter({ hasText: "B" }),
          ).toHaveAttribute("style", /text-shadow: (?!none)/, {
            timeout: 15000,
          });
        } else if (board === "arduino-uno") {
          await expect(page.getByText(/D13 LED: ON/)).toBeVisible({
            timeout: 15000,
          });
        } else {
          const led = page.locator(".led-status-text");
          await expect(led).toContainText(/\bON\b/, { timeout: 15000 });
          if (sample.id === "rp2040-blink") {
            await expect(led).toContainText(/\bOFF\b/, { timeout: 15000 });
          }
        }
      } else if (sample.id.startsWith("scenario-")) {
        // These fixtures wait for scenario inputs; scenario.spec.ts runs
        // their scenarios. Here they only have to boot.
        if (["scenario-s1", "scenario-s3", "scenario-uno"].includes(sample.id)) {
          await expect(
            uartText(page),
          ).toHaveValue(/ready/, { timeout: 15000 });
        } else {
          await expect(status).toHaveText("Running");
        }
      } else if (sample.id === "bluepill-uart-irq") {
        const led = page.locator(".led-status-text");
        await expect(led).toContainText("PC13: ON");
        await showTerminal(page);
        await showLine(page);
        const input = page.getByRole("textbox", { name: "Send to UART0" });
        await input.fill("echo");
        await input.press("Enter");
        await expect(uartText(page)).toHaveValue(/^echo/);
        const a0 = page.locator('[data-pin-label="A0"]');
        await a0.click();
        await page.getByRole("switch", { name: "Drive high" }).click();
        await expect(a0).toHaveAttribute("aria-label", /driven high/);
        await page.getByRole("switch", { name: "Drive high" }).click();
        await expect(led).toContainText("PC13: OFF");
      } else if (sample.id === "h743-eth-ping") {
        await expect(uartText(page)).toHaveValue(/ready/);
      } else if (sample.id === "h743-hello") {
        await expect(uartText(page)).toHaveValue(/hello\s+0/);
      } else if (sample.id === "h743-uart-exti") {
        await expect(page.getByText("0 ticks", { exact: true })).toHaveCount(0);
        await page.locator(".pico-board-svg svg").getByRole("button", { name: "B1 (user button)" }).click();
        await expect(uartText(page)).toHaveValue("B");
        await expect(page.locator(".led-status-text").first()).toContainText("LD1: ON");
      } else if (sample.id === "g071-freertos") {
        await expect(uartText(page)).toHaveValue("A\nB\nA\nB\nT\nA\nB\n", { timeout: 15000 });
      } else if (sample.id === "l476-uart-exti") {
        await expect(page.getByText("0 ticks", { exact: true })).toHaveCount(0);
        await page.locator(".pico-board-svg svg").getByRole("button", { name: "B1 (user button)" }).click();
        await expect(uartText(page)).toHaveValue("B1");
      } else if (sample.id === "nucleo-eeprom") {
        const saved = "Press the blue USER button to add 1, then RESET to read it again.\n";
        const button = (name: string) => page.locator(".pico-board-svg svg").getByRole("button", { name, exact: true });
        await expect(uartText(page)).toHaveValue(`Count read from the EEPROM: 0\n${saved}`, { timeout: 15000 });
        for (const count of [1, 2]) {
          await button("B1 (user button)").click();
          await expect(uartText(page)).toHaveValue(new RegExp(`Saved: ${count}\n$`), { timeout: 15000 });
        }
        await button("RESET").click();
        await expect(uartText(page)).toHaveValue(new RegExp(`Count read from the EEPROM: 2\n${saved}$`), { timeout: 15000 });
      } else if (sample.id === "press") {
        await expect(uartText(page)).toHaveValue("ready\n", { timeout: 15000 });
        const led = page.locator(".led-status-text");
        for (let text = "ready\n", i = 0; i < 2; i++) {
          await page.getByRole("button", { name: "Press pin" }).hover();
          await page.mouse.down();
          await expect(led).toContainText(/\bON\b/);
          await expect(uartText(page)).toHaveValue(text += "pressed\n");
          await page.mouse.up();
          await expect(led).toContainText(/\bOFF\b/);
          await expect(uartText(page)).toHaveValue(text += "released\n");
        }
      } else if (sample.id === "rp2040-ws2812") {
        const pixel = page.getByRole("img", { name: /^Pixel \d+, #/ });
        await expect(pixel).toHaveCount(256, { timeout: 15000 });
        const colours = () => pixel.evaluateAll(all => all.map(one => one.getAttribute("aria-label")).join());
        await expect.poll(async () => new Set((await colours()).match(/#\w{6}/g)).size, { timeout: 15000 }).toBeGreaterThan(20);
        const before = await colours();
        await expect.poll(colours).not.toBe(before);
      } else if (sample.id === "rp2040-st7789") {
        const lcd = page.getByLabel("ST7789", { exact: true });
        await expect(lcd).toHaveAttribute("height", "135");
        await expect.poll(() => lcd.evaluate((canvas: HTMLCanvasElement) => {
          const context = canvas.getContext("2d")!;
          return [20, 65, 110].map(y => Array.from(context.getImageData(100, y, 1, 1).data.slice(0, 3)));
        }), { timeout: 15000 }).toEqual([[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
      } else if (sample.id === "g071-uart-exti") {
        await expect(page.getByText("0 ticks", { exact: true })).toHaveCount(0);
        await page.locator(".pico-board-svg svg").getByRole("button", { name: "B1 (user button)" }).click();
        await expect(uartText(page)).toHaveValue("10", { timeout: 15000 });
      } else {
        const expected = sample.id.endsWith("-shell") ? /uart:~\$/
          : sample.id.endsWith("-philosophers") ? /EATING/
          : sample.id === "embassy-rp2040-hello" ? /embassy up/
          : sample.id === "bluepill-adc" ? /A0=0x[0-9a-f]{3}\n/
          : sample.id === "bluepill-freertos" ? /^A 1\nQ 1\nB 1\nA 2\n/
          : sample.id.endsWith("-freertos") ? /A 1/
          : sample.id.endsWith("-uart-irq") ? /IRQ ready/
          : sample.id === "rp2040-uart-echo"
          ? /port0 ready/
          : sample.id === "rp2350-uart-hi"
            ? /hi/
            : /Hello/;
        await expect(
          uartText(page),
        ).toHaveValue(expected, { timeout: 15000 });
        if (sample.id.endsWith("-uart-irq")) {
          const led = page.locator(".led-status-text");
          await expect(led).toContainText(/\bON\b/, { timeout: 15000 });
          await expect(led).toContainText(/\bOFF\b/, { timeout: 15000 });
        }
        if (sample.id.endsWith("-freertos")) {
          await showLine(page);
          const input = page.getByRole("textbox", { name: "Send to UART0" });
          await input.fill("ok!");
          await input.press("Enter");
          await expect(uartText(page)).toHaveValue(/DONE/, { timeout: 15000 });
        }
        if (sample.id === "rp2040-uart-echo") {
          await expect(
            uartText(page, 1),
          ).toHaveValue(/port1 ready/, { timeout: 15000 });
        }
      }

      await page.getByRole("group", { name: "Emulator controls" }).getByRole("button", { name: "Reset", exact: true }).click();
      await expect(status).toHaveText("Ready");
      if (sample.id.endsWith("-usb-serial")) {
        await expect(page.locator(".usb-socket")).toHaveAccessibleName("Connect USB");
        await expect(page.getByLabel("USB output")).toHaveValue("");
      }
      await expect(page.getByText("0 ticks")).toBeVisible();
      await expect(page.locator(".elf-file-name")).toHaveText(
        `${sample.id}.elf`,
      );
      await showTerminal(page);
      await expect(uartText(page)).toHaveValue("");
      await expect.poll(() => terminalScreen(page)).toBe("");
    });
  }
}

test("samples load over plain HTTP", async ({ page }) => {
  // A LAN address is not a secure context, so browsers leave SubtleCrypto out.
  await page.addInitScript(() => Object.defineProperty(Crypto.prototype, "subtle", { value: undefined }));
  await page.goto("/?board=pico");
  await firmwareMenu(page);
  await page.locator("#firmware-menu .elf-sample-row").first().click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
});

test("a sample that differs from the manifest is refused", async ({ page }) => {
  await page.route("**/firmware/*.elf", async (route) => {
    const response = await route.fetch();
    const body = Buffer.from(await response.body());
    body[body.length - 1] ^= 1;
    await route.fulfill({ response, body });
  });
  await page.goto("/?board=pico");
  await firmwareMenu(page);
  await page.locator("#firmware-menu .elf-sample-row").first().click();
  await expect(page.getByRole("alert").first()).toContainText("Rebuild samples");
});
