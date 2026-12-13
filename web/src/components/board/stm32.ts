import type { Board } from "../../wasm";
import { BLUE_PILL } from "./bluePill";
import type { Stm32Profile } from "./boardProfile";
import { NUCLEO64_PROFILES } from "./nucleo64";

export const STM32_PROFILES: Partial<Record<Board, Stm32Profile>> = {
  ...NUCLEO64_PROFILES,
  "blue-pill": BLUE_PILL,
};
