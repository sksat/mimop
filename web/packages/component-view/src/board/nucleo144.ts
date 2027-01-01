import { NUCLEO_H743ZI2_HEADERS as connectors, NUCLEO_H753ZI_HEADERS } from "./generatedPins.ts";
export { connectors };
export function headersFor(board: string) {
  return board === "nucleo-h753zi" ? NUCLEO_H753ZI_HEADERS : connectors;
}

// UM2407 Rev 6 Table 14, default solder bridges on MB1364.
export const NUCLEO144 = {
  boardName: "ST Nucleo-H743ZI2",
  mcuName: "STM32H743ZI",
  coreName: "Cortex-M7",
  buttonGpio: 45,
  // Linear pad indices include PF even though digital drive ends at PD15.
  adcChannelGpio: [
    undefined, undefined, 91, 6, 36, 17, 92, 7, 37, 16, 32, 33, 34, 35, 2, 3, 0, 1, 4, 5,
    undefined, undefined, 89, 87, 85, 83, 90, 88, 86, 84, 93, 94,
  ],
  arduinoAdcChannels: [15, 10, 13, 5, 12, 26],
  adcSignal: (channel: number) => channel < 20 ? `ADC1_INP${channel}`
    : channel < 30 ? `ADC3_INP${channel - 20}` : `ADC2_INP${channel === 30 ? 2 : 6}`,
  bonded: (pin: number) => Number.isInteger(pin) && pin >= 0 && pin < 114,
  // Prefer the lower Zio number on shared pads (D11/D22 and D27/D72).
  padLabels: Object.fromEntries(
    [connectors.CN7, connectors.CN8, connectors.CN9, connectors.CN10].flat()
      .filter(p => p.gpio !== undefined)
      .sort((a, b) => Number(b.label.slice(1)) - Number(a.label.slice(1)))
      .map(p => [p.gpio, p.label]),
  ),
  vcp: { uart: 0, peripheral: "USART3", tx: "PD8", rx: "PD9" },
  leds: [
    { label: "LD1", pad: "PB0", color: "green", activeHigh: true },
    { label: "LD2", pad: "PE1", color: "yellow", activeHigh: true },
    { label: "LD3", pad: "PB14", color: "red", activeHigh: true },
  ],
} as const;

export const MB1364 = {
  "nucleo-h743zi2": NUCLEO144,
  "nucleo-h753zi": { ...NUCLEO144, boardName: "ST Nucleo-H753ZI", mcuName: "STM32H753ZI" },
} as const;
