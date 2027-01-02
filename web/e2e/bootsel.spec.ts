import { expect, test, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { openFile, pause, run, showTerminal, uartText } from "./app";

/** Converts the segments of an ELF file as elf2uf2 does. */
function uf2(elf: Buffer, family: number): Buffer {
  const pages = new Map<number, Buffer>();
  for (let i = 0; i < elf.readUInt16LE(44); i++) {
    const at = elf.readUInt32LE(28) + i * elf.readUInt16LE(42);
    const offset = elf.readUInt32LE(at + 4), address = elf.readUInt32LE(at + 12), size = elf.readUInt32LE(at + 16);
    if (elf.readUInt32LE(at) !== 1) continue;
    for (let n = 0; n < size; n++) {
      const base = address + n - (address + n) % 256;
      if (!pages.has(base)) pages.set(base, Buffer.alloc(256));
      pages.get(base)![address + n - base] = elf[offset + n];
    }
  }
  return Buffer.concat([...pages].sort(([a], [b]) => a - b).map(([address, page], n) => {
    const block = Buffer.alloc(512);
    [0x0a324655, 0x9e5d5157, 0x2000, address, 256, n, pages.size, family].forEach((word, i) => block.writeUInt32LE(word, i * 4));
    page.copy(block, 32);
    block.writeUInt32LE(0x0ab16f30, 508);
    return block;
  }));
}

async function drop(page: Page, name: string, data: Buffer) {
  const transfer = await page.evaluateHandle(([name, data]) => {
    const transfer = new DataTransfer();
    transfer.items.add(new File([Uint8Array.from(atob(data), c => c.charCodeAt(0))], name));
    return transfer;
  }, [name, data.toString("base64")] as const);
  await page.dispatchEvent("body", "drop", { dataTransfer: transfer });
}

const BOARDS = [
  { board: "pico", old: "rp2040-blink.elf", next: "embassy-rp2040-hello.elf", text: /embassy up/, drive: "RPI-RP2", family: 0xe48bff56 },
  { board: "pico2", old: "rp2350-blink.elf", next: "zephyr-pico2-shell.elf", text: /uart:~\$/, drive: "RP2350", family: 0xe48bff59 },
];

for (const { board, old, next, text, drive, family } of BOARDS) {
  test(`${board}: a UF2 file dropped in BOOTSEL mode replaces the firmware`, async ({ page }) => {
    await page.goto(`/?board=${board}`);
    await openFile(page, `public/firmware/${old}`);
    await run(page);
    await page.getByRole("button", { name: "BOOTSEL mode" }).click();
    const notice = page.getByText(`BOOTSEL mode, USB drive ${drive}`);
    await expect(notice).toBeVisible();

    await drop(page, "wrong.uf2", uf2(await readFile(`public/firmware/${next}`), 0x12345678));
    await expect(page.getByRole("alert")).toContainText("12345678");
    await expect(notice).toBeVisible();

    await drop(page, "next.uf2", uf2(await readFile(`public/firmware/${next}`), family));
    await expect(notice).toBeHidden();
    await expect(page.getByRole("button", { name: "Firmware", exact: true })).toContainText("next.uf2");
    await showTerminal(page);
    await expect(uartText(page)).toHaveValue(text, { timeout: 15_000 });
    await pause(page);
  });
}
