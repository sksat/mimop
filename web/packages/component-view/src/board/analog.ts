import type { BoardId as Board } from "./catalog";
import { pinLabel } from "./pinLabel";
import { padName } from "./nucleoHeaders";
import { A_PINS } from "./pinTables";
import { STM32_PROFILES } from "./stm32";

export function adcChannelGpio(board: Board, channel: number): number | undefined {
  if (!Number.isInteger(channel) || channel < 0) return undefined;
  if (board === "nrf52840-dk" || board === "xiao-nrf52840") return [2, 3, 4, 5, 28, 29, 30, 31][channel];
  if (board === "arduino-uno") return A_PINS[channel];
  if (board === "pico" || board === "pico-w" || board === "pico2" || board === "xiao-rp2040" || board === "xiao-rp2350") return channel < 4 ? 26 + channel : undefined;
  return STM32_PROFILES[board]?.adcChannelGpio[channel];
}

export function adcChannelLabel(board: Board, channel: number): string {
  const gpio = adcChannelGpio(board, channel);
  if (board === "arduino-uno") return gpio === undefined ? `ADC${channel}` : pinLabel(board, gpio) ?? `ADC${channel}`;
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
  if (board === "nrf52840-dk" || board === "xiao-nrf52840") return label ? `AIN${channel} (${label})` : `AIN${channel}`;
  if ((board === "xiao-rp2040" || board === "xiao-rp2350") && label) {
    const [digital, analog] = label.split("/");
    return analog ? `${analog} (${digital})` : `ADC${channel} (${label})`;
  }
  return label ? `ADC${channel} (${label})` : `ADC${channel}`;
}
