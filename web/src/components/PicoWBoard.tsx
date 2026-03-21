import type { BoardConfig } from "./BoardRenderer";
import { BoardRenderer } from "./BoardRenderer";
import picoWBoardSvgRaw from "../assets/board-rp-pico-w.svg?raw";

interface PicoWBoardProps {
  ledOn: boolean | undefined;
}

// Pico W pin layout — same 40-pin header as Pico
// GP23, GP24, GP25, GP29 are used internally by CYW43 and not exposed
// but they are not on the pin header anyway (GP23/24/25/29 were never on headers)
// The physical pinout is identical to Pico
function picoWLedTransform(svg: string): string {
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

const PICO_W_CONFIG: BoardConfig = {
  svgRaw: picoWBoardSvgRaw,
  ledLabel: "WL_GPIO0 LED",
  ledSvgTransform: picoWLedTransform,
  pinLayout: {
    viewBox: "0 0 720 1000",
    startY: 61.76,
    spacing: 46.59,
    left: { x: 20, width: 128 },
    right: { x: 573, width: 128 },
    fontSize: 14,
    labelHeight: 24,
    showPinNumbers: true,
  },
  leftPins: [
    { pin: 1, label: "GP0", color: "gpio" },
    { pin: 2, label: "GP1", color: "gpio" },
    { pin: 3, label: "GND", color: "gnd" },
    { pin: 4, label: "GP2", color: "gpio" },
    { pin: 5, label: "GP3", color: "gpio" },
    { pin: 6, label: "GP4", color: "gpio" },
    { pin: 7, label: "GP5", color: "gpio" },
    { pin: 8, label: "GND", color: "gnd" },
    { pin: 9, label: "GP6", color: "gpio" },
    { pin: 10, label: "GP7", color: "gpio" },
    { pin: 11, label: "GP8", color: "gpio" },
    { pin: 12, label: "GP9", color: "gpio" },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 14, label: "GP10", color: "gpio" },
    { pin: 15, label: "GP11", color: "gpio" },
    { pin: 16, label: "GP12", color: "gpio" },
    { pin: 17, label: "GP13", color: "gpio" },
    { pin: 18, label: "GND", color: "gnd" },
    { pin: 19, label: "GP14", color: "gpio" },
    { pin: 20, label: "GP15", color: "gpio" },
  ],
  rightPins: [
    { pin: 40, label: "VBUS", color: "pwr" },
    { pin: 39, label: "VSYS", color: "pwr" },
    { pin: 38, label: "GND", color: "gnd" },
    { pin: 37, label: "3V3_EN", color: "sys" },
    { pin: 36, label: "3V3", color: "pwr" },
    { pin: 35, label: "ADC_VREF", color: "adc" },
    { pin: 34, label: "GP28", color: "adc" },
    { pin: 33, label: "GND", color: "gnd" },
    { pin: 32, label: "GP27", color: "adc" },
    { pin: 31, label: "GP26", color: "adc" },
    { pin: 30, label: "RUN", color: "sys" },
    { pin: 29, label: "GP22", color: "gpio" },
    { pin: 28, label: "GND", color: "gnd" },
    { pin: 27, label: "GP21", color: "gpio" },
    { pin: 26, label: "GP20", color: "gpio" },
    { pin: 25, label: "GP19", color: "gpio" },
    { pin: 24, label: "GP18", color: "gpio" },
    { pin: 23, label: "GND", color: "gnd" },
    { pin: 22, label: "GP17", color: "gpio" },
    { pin: 21, label: "GP16", color: "gpio" },
  ],
  // Pico W SWD through-holes are internal (between RP2040 and CYW43439), not on the board edge
  bottomPins: [],
};

export function PicoWBoard({ ledOn }: PicoWBoardProps) {
  return <BoardRenderer ledOn={ledOn} config={PICO_W_CONFIG} />;
}
