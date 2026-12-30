import type { Stm32Profile } from "./boardProfile";
import type { BoardConfig } from "./Renderer";

const pins: Pick<BoardConfig, "leftPins" | "rightPins" | "bottomPins"> = {
  leftPins: [
    { pin: 1, label: "B12", color: "gpio", gpio: 28 },
    { pin: 2, label: "B13", color: "gpio", gpio: 29 },
    { pin: 3, label: "B14", color: "gpio", gpio: 30 },
    { pin: 4, label: "B15", color: "gpio", gpio: 31 },
    { pin: 5, label: "A8", color: "gpio", gpio: 8 },
    { pin: 6, label: "A9/TX1", color: "uart", gpio: 9 },
    { pin: 7, label: "A10/RX1", color: "uart", gpio: 10 },
    { pin: 8, label: "A11", color: "gpio", gpio: 11 },
    { pin: 9, label: "A12", color: "gpio", gpio: 12 },
    { pin: 10, label: "A15", color: "gpio", gpio: 15 },
    { pin: 11, label: "B3", color: "gpio", gpio: 19 },
    { pin: 12, label: "B4", color: "gpio", gpio: 20 },
    { pin: 13, label: "B5", color: "gpio", gpio: 21 },
    { pin: 14, label: "B6", color: "gpio", gpio: 22 },
    { pin: 15, label: "B7", color: "gpio", gpio: 23 },
    { pin: 16, label: "B8", color: "gpio", gpio: 24 },
    { pin: 17, label: "B9", color: "gpio", gpio: 25 },
    { pin: 18, label: "5V", color: "pwr" },
    { pin: 19, label: "G", color: "gnd" },
    { pin: 20, label: "3V3", color: "pwr" },
  ],
  rightPins: [
    { pin: 1, label: "G", color: "gnd" },
    { pin: 2, label: "G", color: "gnd" },
    { pin: 3, label: "3V3", color: "pwr" },
    { pin: 4, label: "R", color: "sys" },
    { pin: 5, label: "B11/RX3", color: "uart", gpio: 27 },
    { pin: 6, label: "B10/TX3", color: "uart", gpio: 26 },
    { pin: 7, label: "B1", color: "adc", gpio: 17 },
    { pin: 8, label: "B0", color: "adc", gpio: 16 },
    { pin: 9, label: "A7", color: "adc", gpio: 7 },
    { pin: 10, label: "A6", color: "adc", gpio: 6 },
    { pin: 11, label: "A5", color: "adc", gpio: 5 },
    { pin: 12, label: "A4", color: "adc", gpio: 4 },
    { pin: 13, label: "A3/RX2", color: "uart", gpio: 3 },
    { pin: 14, label: "A2/TX2", color: "uart", gpio: 2 },
    { pin: 15, label: "A1", color: "adc", gpio: 1 },
    { pin: 16, label: "A0", color: "adc", gpio: 0 },
    { pin: 17, label: "C15", color: "gpio", gpio: 47 },
    { pin: 18, label: "C14", color: "gpio", gpio: 46 },
    { pin: 19, label: "C13", color: "gpio", gpio: 45 },
    { pin: 20, label: "VB", color: "pwr" },
  ],
  bottomPins: [
    { pin: 1, label: "3V3", color: "pwr" },
    { pin: 2, label: "IO", color: "debug", gpio: 13 },
    { pin: 3, label: "CLK", color: "debug", gpio: 14 },
    { pin: 4, label: "G", color: "gnd" },
  ],
};

export const BLUE_PILL = {
  boardName: "Blue Pill (STM32F103C8)",
  pins,
  // DS5319 Table 5, LQFP48.
  adcChannelGpio: [0, 1, 2, 3, 4, 5, 6, 7, 16, 17],
  // The 8 MHz HSE crystal pads remain bonded GPIOs.
  padLabels: { 48: "PD0 (OSC_IN)", 49: "PD1 (OSC_OUT)" },
  bonded(pin: number) {
    return Number.isInteger(pin) && pin >= 0 && (pin < 32 || (pin >= 45 && pin <= 49));
  },
} satisfies Stm32Profile;
