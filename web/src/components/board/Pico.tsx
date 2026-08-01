import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import picoBoardSvgRaw from "../../assets/board-rp-pico.svg?raw";

import type { GpioSnapshot } from "../../worker/protocol";

interface PicoBoardProps {
  ledOn: boolean | undefined;
  /** UI-6: real-time GPIO output snapshot (optional; overlay disabled when undefined). */
  gpio?: GpioSnapshot;
}

function picoLedTransform(svg: string): string {
  const glowCircles =
    '<circle cx="251.98" cy="119.74" r="25" fill="rgba(0,255,68,0.12)" />' +
    '<circle cx="251.98" cy="119.74" r="16" fill="rgba(0,255,68,0.25)" />' +
    '<circle cx="251.98" cy="119.74" r="10" fill="rgba(0,255,68,0.5)" />';
  const ledGlow =
    "fill:#66ff99;filter:drop-shadow(0 0 8px rgba(0,255,68,1)) drop-shadow(0 0 18px rgba(0,255,68,0.9)) drop-shadow(0 0 35px rgba(0,255,68,0.6)) drop-shadow(0 0 60px rgba(0,255,68,0.3))";
  return svg.replace(
    '<circle class="cls-20"',
    `${glowCircles}<circle class="cls-20" style="${ledGlow}" r="7"`,
  );
}

const PICO_CONFIG: BoardConfig = {
  svgRaw: picoBoardSvgRaw,
  ledLabel: "GPIO25 LED",
  ledSvgTransform: picoLedTransform,
  pinLayout: {
    viewBox: "0 0 720 1000",
    startY: 61.76,
    spacing: 46.59,
    left: { x: 20, width: 128 },
    right: { x: 573, width: 128 },
    fontSize: 14,
    labelHeight: 24,
    showPinNumbers: true,
    bottom: { y: 978, startX: 314, spacing: 47, width: 40, fontSize: 9 },
  },
  // Physical pin `pin` and MCU GPIO `gpio` differ — GP0 is header pin 1
  // but GPIO 0. UI-6 needs `gpio` for the output-state bitmask lookup.
  leftPins: [
    { pin: 1, label: "GP0", color: "gpio", gpio: 0 },
    { pin: 2, label: "GP1", color: "gpio", gpio: 1 },
    { pin: 3, label: "GND", color: "gnd" },
    { pin: 4, label: "GP2", color: "gpio", gpio: 2 },
    { pin: 5, label: "GP3", color: "gpio", gpio: 3 },
    { pin: 6, label: "GP4", color: "gpio", gpio: 4 },
    { pin: 7, label: "GP5", color: "gpio", gpio: 5 },
    { pin: 8, label: "GND", color: "gnd" },
    { pin: 9, label: "GP6", color: "gpio", gpio: 6 },
    { pin: 10, label: "GP7", color: "gpio", gpio: 7 },
    { pin: 11, label: "GP8", color: "gpio", gpio: 8 },
    { pin: 12, label: "GP9", color: "gpio", gpio: 9 },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 14, label: "GP10", color: "gpio", gpio: 10 },
    { pin: 15, label: "GP11", color: "gpio", gpio: 11 },
    { pin: 16, label: "GP12", color: "gpio", gpio: 12 },
    { pin: 17, label: "GP13", color: "gpio", gpio: 13 },
    { pin: 18, label: "GND", color: "gnd" },
    { pin: 19, label: "GP14", color: "gpio", gpio: 14 },
    { pin: 20, label: "GP15", color: "gpio", gpio: 15 },
  ],
  rightPins: [
    { pin: 40, label: "VBUS", color: "pwr" },
    { pin: 39, label: "VSYS", color: "pwr" },
    { pin: 38, label: "GND", color: "gnd" },
    { pin: 37, label: "3V3_EN", color: "sys" },
    { pin: 36, label: "3V3", color: "pwr" },
    { pin: 35, label: "ADC_VREF", color: "adc" },
    { pin: 34, label: "GP28", color: "adc", gpio: 28 },
    { pin: 33, label: "GND", color: "gnd" },
    { pin: 32, label: "GP27", color: "adc", gpio: 27 },
    { pin: 31, label: "GP26", color: "adc", gpio: 26 },
    { pin: 30, label: "RUN", color: "sys" },
    { pin: 29, label: "GP22", color: "gpio", gpio: 22 },
    { pin: 28, label: "GND", color: "gnd" },
    { pin: 27, label: "GP21", color: "gpio", gpio: 21 },
    { pin: 26, label: "GP20", color: "gpio", gpio: 20 },
    { pin: 25, label: "GP19", color: "gpio", gpio: 19 },
    { pin: 24, label: "GP18", color: "gpio", gpio: 18 },
    { pin: 23, label: "GND", color: "gnd" },
    { pin: 22, label: "GP17", color: "gpio", gpio: 17 },
    { pin: 21, label: "GP16", color: "gpio", gpio: 16 },
  ],
  bottomPins: [
    { pin: 0, label: "SWCLK", color: "debug" },
    { pin: 0, label: "GND", color: "gnd" },
    { pin: 0, label: "SWDIO", color: "debug" },
  ],
};

export function PicoBoard({ ledOn, gpio }: PicoBoardProps) {
  return <BoardRenderer ledOn={ledOn} config={PICO_CONFIG} gpio={gpio} />;
}
