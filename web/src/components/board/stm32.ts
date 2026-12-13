import type { Board } from "../../wasm";
import { BLUE_PILL } from "./bluePill";
import { NUCLEO64_PROFILES, type Nucleo64Profile } from "./nucleo64";

type Stm32Profile = Pick<Nucleo64Profile, "pins" | "bonded" | "adcChannelGpio">
  & Partial<Pick<Nucleo64Profile, "buttonGpio" | "arduinoAdcChannels">>;

export const STM32_PROFILES: Partial<Record<Board, Stm32Profile>> = {
  ...NUCLEO64_PROFILES,
  "blue-pill": BLUE_PILL,
};
