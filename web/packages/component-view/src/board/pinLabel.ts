import { nrfPad } from "./nrfPins";
import type { BoardId as Board } from "./catalog.js";
import { PICO_LEFT_PINS, PICO_RIGHT_PINS } from "./picoFamily";
import { D_PINS_LOW, D_PINS_HIGH, A_PINS, XIAO_2040_PINS, XIAO_2350_PINS, XIAO_CH32_PINS } from "./pinTables";
import { STM32_PROFILES } from "./stm32";
import { edgePins } from "./generatedPins";

export function pinLabel(board: Board, pin: number): string | undefined {
  if (board === "nrf52840-dk" || board === "xiao-nrf52840") return pin >= 0 && pin < 48 ? nrfPad(pin) : undefined;
  if (board === "arduino-uno") {
    const low = D_PINS_LOW.indexOf(pin);
    if (low >= 0) return `D${low}`;
    const high = D_PINS_HIGH.indexOf(pin);
    if (high >= 0) return `D${high + 8}`;
    const analog = A_PINS.indexOf(pin);
    return analog >= 0 ? `A${analog}` : undefined;
  }
  if (Object.hasOwn(edgePins, board)) {
    const { leftPins, rightPins } = edgePins[board as keyof typeof edgePins];
    return [...leftPins, ...rightPins].find(p => p.gpio === pin)?.label.split("/")[0];
  }
  const profile = STM32_PROFILES[board];
  if (profile) {
    const header = profile.pins && [...profile.pins.leftPins, ...profile.pins.rightPins].find((p) => p.gpio === pin);
    if (header) return header.label.split("/")[0];
    if (pin === profile.buttonGpio) return "B1";
    if (profile.bonded(pin)) return profile.padLabels?.[pin] ?? `P${"ABCDEFGH"[pin >>> 4]}${pin & 15}`;
    return undefined;
  }
  const pins = board === "xiao-rp2040" ? XIAO_2040_PINS
    : board === "xiao-rp2350" ? XIAO_2350_PINS
    : board === "xiao-ch32x035" ? XIAO_CH32_PINS
      : { leftPins: PICO_LEFT_PINS, rightPins: PICO_RIGHT_PINS };
  return [...pins.leftPins, ...pins.rightPins].find((p) => p.gpio === pin)?.label;
}
