import type { Stm32Profile } from "./boardProfile";
import { BLUE_PILL_PINS as pins } from "./generatedPins.ts";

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
