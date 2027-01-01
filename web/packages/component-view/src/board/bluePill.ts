import { padProfiles } from "./generatedCatalog.ts";
import type { Stm32Profile } from "./boardProfile";
import { BLUE_PILL_PINS as pins } from "./generatedPins.ts";

export const BLUE_PILL = {
  boardName: "Blue Pill (STM32F103C8)",
  pins,
  ...padProfiles["blue-pill"],
  // The 8 MHz HSE crystal pads remain bonded GPIOs.
  padLabels: { 48: "PD0 (OSC_IN)", 49: "PD1 (OSC_OUT)" },
} satisfies Stm32Profile;
