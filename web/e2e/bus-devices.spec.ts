import { shareMenu, connections, loadExample } from "./app";
import { existsSync } from "node:fs";
import { expect, test, type Locator, type Page } from "@playwright/test";

function gpioElf() {
  const flash = 0x08000000;
  const reset = flash + 9; // Thumb entry immediately after the two vectors.
  const image = Buffer.alloc(40);
  image.writeUInt32LE(0x20020000, 0);
  image.writeUInt32LE(reset, 4);
  image.writeUInt16LE(0x4805, 8);  // ldr r0, [pc, #20]  (RCC_AHB1ENR)
  image.writeUInt16LE(0x6801, 10); // ldr r1, [r0]
  image.writeUInt16LE(0x2202, 12); // movs r2, #2        (GPIOBEN)
  image.writeUInt16LE(0x4311, 14); // orrs r1, r2
  image.writeUInt16LE(0x6001, 16); // str r1, [r0]
  image.writeUInt16LE(0x4804, 18); // ldr r0, [pc, #16]  (GPIOB)
  image.writeUInt16LE(0x210a, 20); // movs r1, #10       (two 0b10 fields)
  image.writeUInt16LE(0x0409, 22); // lsls r1, r1, #16   (PB8 and PB9)
  image.writeUInt16LE(0x6001, 24); // str r1, [r0]       (MODER)
  image.writeUInt16LE(0x2144, 26); // movs r1, #0x44     (AF4 for both pins)
  image.writeUInt16LE(0x6241, 28); // str r1, [r0, #36]  (AFRH)
  image.writeUInt16LE(0xe7fe, 30); // b .
  image.writeUInt32LE(0x40023830, 32);
  image.writeUInt32LE(0x40020400, 36);

  const buffer = Buffer.alloc(84 + image.length);
  buffer.set([0x7f, 0x45, 0x4c, 0x46, 1, 1, 1], 0);
  buffer.writeUInt16LE(2, 16); // ET_EXEC
  buffer.writeUInt16LE(40, 18); // ARM
  buffer.writeUInt32LE(1, 20);
  buffer.writeUInt32LE(reset, 24);
  buffer.writeUInt32LE(52, 28);
  buffer.writeUInt16LE(52, 40);
  buffer.writeUInt16LE(32, 42);
  buffer.writeUInt16LE(1, 44);
  buffer.writeUInt16LE(40, 46);
  buffer.writeUInt32LE(1, 52); // PT_LOAD
  buffer.writeUInt32LE(84, 56);
  buffer.writeUInt32LE(flash, 60);
  buffer.writeUInt32LE(flash, 64);
  buffer.writeUInt32LE(image.length, 68);
  buffer.writeUInt32LE(image.length, 72);
  buffer.writeUInt32LE(5, 76); // R+X
  buffer.writeUInt32LE(4, 80);
  image.copy(buffer, 84);
  return { name: "gpio.elf", mimeType: "application/octet-stream", buffer };
}

const panelName = "SPI / I2C devices";
const eeprom = "24c02@0x50,scl=PB8,sda=PB9";

async function openDevices(page: Page) {
  await page.goto("/?board=pico");
  await page.getByRole("combobox", { name: "Board" }).selectOption("nucleo-f411re");
  const panel = page.getByRole("group", { name: panelName });
  await connections(page);
  await panel.getByText(panelName, { exact: true }).click();
  return panel;
}

async function addDevice(panel: Locator, spec: string) {
  await panel.getByLabel("Device spec").fill(spec);
  await panel.getByRole("button", { name: "Add", exact: true }).click();
}

test("Nucleo firmware routes the I2C EEPROM and leaves SPI pins unmuxed", async ({ page }) => {
  const panel = await openDevices(page);
  const state = page.getByRole("status", { name: "Emulator state" });
  await addDevice(panel, eeprom);
  const i2c = panel.locator(".bus-device").filter({ hasText: eeprom });
  await expect(i2c).toContainText("Pending firmware load");

  await page.getByRole("group", { name: "Emulator controls" }).getByLabel("Firmware file").setInputFiles(gpioElf());
  await expect(state).toHaveText("Ready");
  await expect(i2c).toContainText("I2C1");
  await expect(i2c).toContainText("pins not muxed");

  await page.getByRole("button", { name: "Run", exact: true }).click();
  await connections(page);
  await expect(i2c).toContainText("routed");
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect(state).toHaveText("Paused");
  await connections(page);
  await expect(i2c).toContainText("routed");

  const spi = "spi-echo,sck=PA5,mosi=PA7";
  await addDevice(panel, spi);
  await expect(panel.locator(".bus-device").filter({ hasText: spi })).toContainText("pins not muxed");
});

test("invalid and ambiguous pin assignments preserve the device list", async ({ page }) => {
  const panel = await openDevices(page);
  await addDevice(panel, eeprom);
  const specs = panel.locator("code");
  await expect(specs).toHaveText([eeprom]);

  await addDevice(panel, "24c02,scl=PB8,sda=PA0");
  await expect(panel.getByRole("alert")).toContainText("no matching I2C");
  await expect(specs).toHaveText([eeprom]);

  await addDevice(panel, "spi-regs,sck=PB3,miso=PB4,mosi=PB5");
  await expect(panel.getByRole("alert")).toContainText("ambiguous");
  await expect(specs).toHaveText([eeprom]);
});

test("switching to Pico removes the SPI / I2C devices section", async ({ page }) => {
  await openDevices(page);
  await page.getByRole("combobox", { name: "Board" }).selectOption("pico");
  await expect(page.getByText(panelName, { exact: true })).toHaveCount(0);
});

test.describe("F411RE EEPROM sample", () => {
  test.skip(!existsSync("public/firmware/nucleo-eeprom.elf") && !process.env.CI, "Build samples with pnpm build:samples");

  test("shares an EEPROM through a clipboard round trip", async ({ page, context, browser }) => {
    const panel = await openDevices(page);
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(page.url()).origin });
    await addDevice(panel, eeprom);
    await expect(panel.locator("code")).toHaveText(eeprom);
    await loadExample(page, "nucleo-eeprom");
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await shareMenu(page);
    await page.getByRole("button", { name: "Copy link", exact: true }).click();
    const url = await page.evaluate(() => navigator.clipboard.readText());
    expect(new URLSearchParams(new URL(url).hash.slice(1)).get("dev")).toBe(eeprom);

    const openedContext = await browser.newContext();
    try {
      const opened = await openedContext.newPage();
      await opened.goto(url);
      await expect(opened.getByRole("status").filter({ hasText: "Opened from a shared link" })).toBeVisible();
      const restored = opened.getByRole("group", { name: panelName });
      await connections(opened);
      await restored.getByText(panelName, { exact: true }).click();
      await expect(restored.locator("code")).toHaveText(eeprom);
      await expect(opened.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
      await opened.getByRole("button", { name: "Run", exact: true }).click();
      await expect(opened.getByRole("textbox", { name: "UART0 Output (output)" }))
        .toHaveValue("*\n", { timeout: 15000 });
      await connections(opened);
      await expect(restored.getByText("routed", { exact: true })).toBeVisible();
    } finally {
      await openedContext.close();
    }
  });

  for (const source of ["panel", "share link", "no device"]) {
    test(`reads back the byte or reports NACK with ${source}`, async ({ page }) => {
      const panel = page.getByRole("group", { name: panelName });
      if (source === "share link") {
        await page.goto(`/#v=3&board=nucleo-f411re&sample=nucleo-eeprom&dev=${encodeURIComponent(eeprom)}`);
        await expect(page.getByRole("status").filter({ hasText: "Opened from a shared link" })).toBeVisible();
        await connections(page);
        await panel.getByText(panelName, { exact: true }).click();
      } else {
        await openDevices(page);
        if (source === "panel") {
          await addDevice(panel, eeprom);
          await expect(panel.locator("code")).toHaveText(eeprom);
        }
        await loadExample(page, "nucleo-eeprom");
      }
      await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
      await page.getByRole("button", { name: "Run", exact: true }).click();
      await expect(page.getByRole("textbox", { name: "UART0 Output (output)" }))
        .toHaveValue(source === "no device" ? "!\n" : "*\n", { timeout: 15000 });
      if (source !== "no device") {
        await expect(panel.locator("code")).toHaveText(eeprom);
        await connections(page);
        await expect(panel.getByText("routed", { exact: true })).toBeVisible();
        await expect(page.locator('[data-pin-label="D15/PB8"] [data-linked="true"]')).toHaveText("SCL");
        await expect(page.locator('[data-pin-label="D14/PB9"] [data-linked="true"]')).toHaveText("SDA");
      }
    });
  }
});
