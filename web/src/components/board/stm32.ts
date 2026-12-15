import type { Board } from "../../wasm";
import { NUCLEO144 } from "./nucleo144";
import { BLUE_PILL } from "./bluePill";
import type { Stm32Profile } from "./boardProfile";
import { NUCLEO64_PROFILES } from "./nucleo64";

export const STM32_PROFILES: Partial<Record<Board, Stm32Profile>> = {
  ...NUCLEO64_PROFILES,
  "nucleo-h743zi2": NUCLEO144,
  "blue-pill": BLUE_PILL,
};
