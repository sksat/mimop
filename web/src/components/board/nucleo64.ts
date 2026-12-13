import type { Board } from "../../wasm";
import type { BoardConfig } from "./Renderer";
import { NUCLEO_F411RE_PINS } from "./pinTables";

export interface Nucleo64Profile {
  boardName: string;
  silkscreen: string;
  mcuName: string;
  coreName: string;
  ledLabel: string;
  pins: Pick<BoardConfig, "leftPins" | "rightPins">;
  buttonGpio: number;
  adcChannelGpio: readonly (number | undefined)[];
  arduinoAdcChannels: readonly number[];
  bonded(pin: number): boolean;
}

export const NUCLEO64_PROFILES = {
  "nucleo-f411re": {
    boardName: "ST Nucleo-F411RE",
    silkscreen: "NUCLEO-F411RE",
    mcuName: "STM32F411RE",
    coreName: "Cortex-M4F",
    ledLabel: "LD2",
    pins: NUCLEO_F411RE_PINS,
    buttonGpio: 45, // UM1724 B1 on PC13
    adcChannelGpio: [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 32, 33, 34, 35, 36, 37],
    // PA2/PA3 are on the ST-LINK VCP with stock solder bridges.
    arduinoAdcChannels: [0, 1, 4, 8, 11, 10],
    bonded(pin) {
      // DS10314 LQFP64: VCAP_1 takes PB11's pad and only PD2 is bonded on port D.
      return Number.isInteger(pin) && pin >= 0 && ((pin < 48 && pin !== 27) || pin === 50);
    },
  },
} satisfies Partial<Record<Board, Nucleo64Profile>>;

export function nucleo64Profile(board: Board): Nucleo64Profile | undefined {
  const profiles: Partial<Record<Board, Nucleo64Profile>> = NUCLEO64_PROFILES;
  return profiles[board];
}
