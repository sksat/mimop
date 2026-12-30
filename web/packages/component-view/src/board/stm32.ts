import type { BoardId as Board } from "./catalog";
import { MB1364 } from "./nucleo144";
import { BLUE_PILL } from "./bluePill";
import type { Stm32Profile } from "./boardProfile";
import { NUCLEO64_PROFILES } from "./nucleo64";

export const STM32_PROFILES: Partial<Record<Board, Stm32Profile>> = {
  ...NUCLEO64_PROFILES,
  ...MB1364,
  "blue-pill": BLUE_PILL,
};
