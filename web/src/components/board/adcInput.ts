import * as catalog from "@sksat/mimop-component-view/data";
import { nativeBoard } from "../../nativeBoard";

export function adcChannelGpio(board: Board, channel: number) {
  return catalog.adcChannelGpio(nativeBoard(board)?.inventory.profile ?? board, channel);
}

export function adcChannelLabel(board: Board, channel: number) {
  return catalog.adcChannelLabel(nativeBoard(board)?.inventory.profile ?? board, channel);
}
import type { Board } from "../../wasm";
import type { InputCapabilities } from "../../recording/types";

export function adcChannels(caps: InputCapabilities): number[] {
  return Array.from({ length: 32 }, (_, channel) => channel)
    .filter((channel) => ((caps.adcChannels >>> channel) & 1) !== 0);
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

export function adcFullScaleMillivolts(board: Board): number {
  return (nativeBoard(board)?.inventory.profile ?? board) === "arduino-uno" ? 5000 : 3300;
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
