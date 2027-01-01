import type { Board } from "../wasm";

export interface Region {
  name: string;
  base: number;
  size: number;
  flash?: boolean;
  /** A second address of the same memory. */
  alias?: number;
}

const KB = 1024;
const flash = (base: number, kb: number): Region => ({ name: "Flash", base, size: kb * KB, flash: true });
const sram = (base: number, kb: number): Region => ({ name: "SRAM", base, size: kb * KB });

const rp2040 = [flash(0x1000_0000, 2048), sram(0x2000_0000, 264)];
const rp2350 = (flashKb: number) => [flash(0x1000_0000, flashKb), sram(0x2000_0000, 520)];
const stm32 = (flashKb: number, sramKb: number) => [flash(0x0800_0000, flashKb), sram(0x2000_0000, sramKb)];
const stm32h7: Region[] = [
  flash(0x0800_0000, 2048),
  { name: "ITCM", base: 0, size: 64 * KB },
  { name: "DTCM", base: 0x2000_0000, size: 128 * KB },
  { name: "AXI SRAM", base: 0x2400_0000, size: 512 * KB },
  { name: "SRAM1/2", base: 0x3000_0000, size: 256 * KB },
  { name: "SRAM3", base: 0x3004_0000, size: 32 * KB },
  { name: "SRAM4", base: 0x3800_0000, size: 64 * KB },
  { name: "Backup SRAM", base: 0x3880_0000, size: 4 * KB },
];

/** AVR toolchains put data addresses above this offset in ELF files. */
export const AVR_DATA = 0x80_0000;

const atmega328p: Region[] = [flash(0, 32), { name: "SRAM", base: AVR_DATA + 0x100, size: 2 * KB }];

export const BOARD_MEMORY: Record<Board, Region[]> = {
  pico: rp2040,
  "xiao-rp2040": rp2040,
  pico2: rp2350(4096),
  "xiao-rp2350": rp2350(2048),
  "arduino-nano": atmega328p,
  "arduino-uno": atmega328p,
  "blue-pill": stm32(64, 20),
  "xiao-ch32x035": [{ ...flash(0, 62), alias: 0x0800_0000 }, sram(0x2000_0000, 20)],
  "nrf52840-dk": [flash(0, 1024), sram(0x2000_0000, 256)],
  "nrf52840-dongle": [flash(0, 1024), sram(0x2000_0000, 256)],
  "xiao-nrf52840": [flash(0, 1024), sram(0x2000_0000, 256)],
  "nucleo-f411re": stm32(512, 128),
  "nucleo-f446re": stm32(512, 128),
  "nucleo-g071rb": stm32(128, 36),
  "nucleo-l476rg": [
    flash(0x0800_0000, 1024),
    { ...sram(0x2000_0000, 96), name: "SRAM1" },
    { name: "SRAM2", base: 0x2001_8000, size: 32 * KB, alias: 0x1000_0000 },
  ],
  "nucleo-h743zi2": stm32h7,
  "nucleo-h753zi": stm32h7,
};
