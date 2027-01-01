import { padName as gpioPad } from "./nucleoHeaders";

export interface PinMark {
  signal: string;
  pin: string;
  linked: boolean;
  reason?: string | null;
  /** The pin belongs to a button, a joystick or an LED. */
  control?: boolean;
}

/** The supply that a header pin carries, under one name for all boards. */
export function rail(label: string) {
  const [name] = label.split(/[ /]/);
  return name === "GND" || name === "5V" ? name : name === "3V3" || name === "VDD" ? "3V3" : undefined;
}

/** The name that a wire to this header pin uses. */
export function wireTarget(pins: ReadonlyMap<string, PinMark>, label: string, gpio?: number) {
  return headerSignal(pins, label, gpio)?.pin ?? rail(label);
}

export function headerSignal(pins: ReadonlyMap<string, PinMark>, label: string, gpio?: number) {
  if (!pins.size) return undefined;
  const [alias, padName] = label.split(/[ /]/);
  const pad = gpio === undefined ? padName ?? alias : gpioPad(gpio);
  return pins.get(pad) ?? pins.get(alias) ?? pins.get(`GP${gpio}`);
}
