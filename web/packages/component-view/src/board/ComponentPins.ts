import { padName as gpioPad } from "./nucleoHeaders";
import { createContext } from "react";

export interface PinMark {
  signal: string;
  pin: string;
  linked: boolean;
  reason?: string | null;
}

export const ComponentPins = createContext<ReadonlyMap<string, PinMark>>(new Map());

export function headerSignal(pins: ReadonlyMap<string, PinMark>, label: string, gpio?: number) {
  if (!pins.size) return undefined;
  const [alias, padName] = label.split(/[ /]/);
  // MB1364 also displays pads outside the PA–PD GPIO snapshot.
  const pad = gpio === undefined ? padName ?? alias : gpioPad(gpio);
  return pins.get(pad) ?? pins.get(alias) ?? pins.get(`GP${gpio}`);
}
