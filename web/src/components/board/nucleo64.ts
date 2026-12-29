import type { Board } from "../../wasm";
import type { Stm32Profile } from "./boardProfile";
import { NUCLEO_MB1136_PINS, NUCLEO_MB1360_PINS } from "./pinTables.ts";

export interface Nucleo64Profile extends Stm32Profile {
  pins: NonNullable<Stm32Profile["pins"]>;
  pcb: "MB1136" | "MB1360";
  silkscreen: string;
  mcuName: string;
  coreName: string;
  ledLabel: string;
  usbLabel: string;
  buttonGpio: number;
  arduinoAdcChannels: readonly number[];
}

const mb1136 = {
  pcb: "MB1136",
  coreName: "Cortex-M4F",
  ledLabel: "LD2",
  usbLabel: "ST-LINK mini-USB",
  pins: NUCLEO_MB1136_PINS,
  buttonGpio: 45,
  adcChannelGpio: [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 32, 33, 34, 35, 36, 37],
  arduinoAdcChannels: [0, 1, 4, 8, 11, 10],
  bonded(pin: number) {
    // F411RE and F446RE LQFP64 lack PB11 and bond only PD2 on port D.
    return Number.isInteger(pin) && pin >= 0 && ((pin < 48 && pin !== 27) || pin === 50);
  },
} as const;

export const NUCLEO64_PROFILES = {
  "nucleo-f411re": {
    ...mb1136,
    boardName: "ST Nucleo-F411RE",
    silkscreen: "NUCLEO-F411RE",
    mcuName: "STM32F411RE",
  },
  "nucleo-f446re": {
    ...mb1136,
    boardName: "ST Nucleo-F446RE",
    silkscreen: "NUCLEO-F446RE",
    mcuName: "STM32F446RE",
  },
  "nucleo-l476rg": {
    ...mb1136,
    boardName: "ST Nucleo-L476RG",
    silkscreen: "NUCLEO-L476RG",
    mcuName: "STM32L476RG",
    adcChannelGpio: [undefined, 32, 33, 34, 35, 0, 1, 2, 3, 4, 5, 6, 7, 36, 37, 16, 17],
    arduinoAdcChannels: [5, 6, 9, 15, 2, 1],
    bonded(pin) {
      return Number.isInteger(pin) && pin >= 0 && (pin < 48 || pin === 50);
    },
  },
  "nucleo-g071rb": {
    pcb: "MB1360",
    boardName: "ST Nucleo-G071RB",
    silkscreen: "NUCLEO-G071RB",
    mcuName: "STM32G071RB",
    coreName: "Cortex-M0+",
    ledLabel: "LD4",
    usbLabel: "ST-LINK USB",
    pins: NUCLEO_MB1360_PINS,
    buttonGpio: 45,
    // DS12232: IN12–14 are internal channels.
    adcChannelGpio: [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 26, undefined, undefined, undefined, 27, 28, 36, 37],
    arduinoAdcChannels: [0, 1, 4, 9, 15, 16],
    bonded(pin) {
      return Number.isInteger(pin) && pin >= 0 && (pin < 55 || pin === 56 || pin === 57);
    },
  },
} satisfies Partial<Record<Board, Nucleo64Profile>>;

export function nucleo64Profile(board: Board): Nucleo64Profile | undefined {
  const profiles: Partial<Record<Board, Nucleo64Profile>> = NUCLEO64_PROFILES;
  return profiles[board];
}
