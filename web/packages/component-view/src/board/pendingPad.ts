import { padName as gpioPad } from "./nucleoHeaders";
import { BLUE_PILL } from "./bluePill.ts";
import { nucleo64Profile } from "./nucleo64.ts";
import { connectors } from "./nucleo144.ts";
import type { BoardId as Board } from "./catalog";

export function pendingPad(board: Board, alias: string) {
  if (board === "nucleo-h743zi2" || board === "nucleo-h753zi") {
    return Object.values(connectors).flat().find(pin => pin.label === alias)?.pad ?? alias;
  }
  const pins = board === "blue-pill" ? BLUE_PILL.pins : nucleo64Profile(board)?.pins;
  if (!pins) return alias;
  const header = [...pins.leftPins, ...pins.rightPins];
  if (board === "blue-pill") header.push(...BLUE_PILL.pins.bottomPins ?? []);
  const gpio = header.find(pin => pin.label.split(/[ /]/)[0] === alias)?.gpio;
  return gpio === undefined ? alias : gpioPad(gpio);
}
