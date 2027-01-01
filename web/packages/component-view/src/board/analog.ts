import type { BoardId as Board } from "./catalog";
import { pinLabel } from "./pinLabel";
import { padName } from "./nucleoHeaders";
import { adcPads, builtinBoards } from "./generatedCatalog";
import { STM32_PROFILES } from "./stm32";

export function adcChannelGpio(board: Board, channel: number): number | undefined {
  if (!Number.isInteger(channel) || channel < 0) return undefined;
  const mcu = part(board);
  return mcu && adcPads[mcu][channel];
}

function part(board: Board) {
  return board === "pico-w" ? "rp2040" : builtinBoards.find(b => b.id === board)?.mcu;
}

export function adcChannelLabel(board: Board, channel: number): string {
  const gpio = adcChannelGpio(board, channel);
  if (part(board) === "atmega328p") return gpio === undefined ? `ADC${channel}` : pinLabel(board, gpio) ?? `ADC${channel}`;
  const profile = STM32_PROFILES[board];
  if (profile) {
    if (gpio === undefined) return `ADC1_IN${channel}`;
    const arduino = profile.arduinoAdcChannels?.indexOf(channel) ?? -1;
    const physical = padName(gpio);
    if (arduino >= 0) return `A${arduino} (${physical})`;
    const signal = profile.adcSignal?.(channel) ?? `ADC1_IN${channel}`;
    return `${signal} (${physical})`;
  }
  if ((board === "pico" || board === "pico-w" || board === "pico2") && channel === 3) return "ADC3 (VSYS/3)";
  const label = gpio === undefined ? undefined : pinLabel(board, gpio);
  if (board === "nrf52840-dk" || board === "nrf52840-dongle" || board === "xiao-nrf52840") return label ? `AIN${channel} (${label})` : `AIN${channel}`;
  if ((board === "xiao-rp2040" || board === "xiao-rp2350") && label) {
    const [digital, analog] = label.split("/");
    return analog ? `${analog} (${digital})` : `ADC${channel} (${label})`;
  }
  return label ? `ADC${channel} (${label})` : `ADC${channel}`;
}
