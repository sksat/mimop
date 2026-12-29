import type { BoardConfig } from "./Renderer";

export interface Stm32Profile {
  boardName: string;
  pins?: Pick<BoardConfig, "leftPins" | "rightPins">;
  bonded(pin: number): boolean;
  adcChannelGpio: readonly (number | undefined)[];
  adcSignal?: (channel: number) => string;
  buttonGpio?: number;
  arduinoAdcChannels?: readonly number[];
  padLabels?: Partial<Record<number, string>>;
}
