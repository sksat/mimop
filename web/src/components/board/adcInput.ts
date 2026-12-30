import { padName } from "@mimop/component-view";
import type { Board } from "../../wasm";
import type { InputCapabilities } from "../../recording/types";
import { pinLabel } from "@mimop/component-view";
import { A_PINS } from "@mimop/component-view";
import { STM32_PROFILES } from "@mimop/component-view";

export function adcChannels(caps: InputCapabilities): number[] {
  return Array.from({ length: 32 }, (_, channel) => channel)
    .filter((channel) => ((caps.adcChannels >>> channel) & 1) !== 0);
}

export function adcChannelGpio(board: Board, channel: number): number | undefined {
  if (!Number.isInteger(channel) || channel < 0) return undefined;
  if (board === "arduino-uno") return A_PINS[channel];
  if (board === "pico" || board === "pico2" || board === "xiao-rp2040" || board === "xiao-rp2350") return channel < 4 ? 26 + channel : undefined;
  return STM32_PROFILES[board]?.adcChannelGpio[channel];
}

export function analogPins(board: Board, caps: InputCapabilities | undefined): Set<number> {
  const pins = caps ? adcChannels(caps).map(channel => adcChannelGpio(board, channel)) : [];
  return new Set(pins.filter(pin => pin !== undefined));
}

export function analogByPin(board: Board, caps: InputCapabilities | undefined, analog: Map<number, number>): Map<number, number> {
  const byPin = new Map<number, number>();
  if (!caps) return byPin;
  for (const channel of adcChannels(caps)) {
    const pin = adcChannelGpio(board, channel);
    const millivolts = analog.get(channel);
    if (pin !== undefined && millivolts !== undefined) byPin.set(pin, millivolts);
  }
  return byPin;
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
  if ((board === "pico" || board === "pico2") && channel === 3) return "ADC3 (VSYS/3)";
  const label = gpio === undefined ? undefined : pinLabel(board, gpio);
  if ((board === "xiao-rp2040" || board === "xiao-rp2350") && label) {
    const [digital, analog] = label.split("/");
    return analog ? `${analog} (${digital})` : `ADC${channel} (${label})`;
  }
  return label ? `ADC${channel} (${label})` : `ADC${channel}`;
}

export function adcFullScaleMillivolts(board: Board): number {
  return board === "arduino-uno" ? 5000 : 3300;
}

export function formatMillivolts(mv: number): string {
  return `${(mv / 1000).toFixed(3)} V`;
}

export function clampMillivolts(value: number, fullScale: number): number {
  return Math.max(0, Math.min(fullScale, Math.round(value)));
}

export function nextAnalogCommit(draft: string, applied: number | undefined, fullScale: number): number | undefined {
  if (draft.trim() === "") return undefined;
  const parsed = Number(draft);
  if (!Number.isFinite(parsed)) return undefined;
  const next = clampMillivolts(parsed, fullScale);
  return next === applied ? undefined : next;
}
