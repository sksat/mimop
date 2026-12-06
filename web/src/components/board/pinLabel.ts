import type { Board } from "../../wasm";
import { PICO_LEFT_PINS, PICO_RIGHT_PINS } from "./picoFamily";
import { D_PINS_LOW, D_PINS_HIGH, A_PINS, XIAO_2040_PINS, XIAO_2350_PINS, NUCLEO_F411RE_PINS } from "./pinTables";

export function pinLabel(board: Board, pin: number): string | undefined {
  if (board === "arduino-uno") {
    const low = D_PINS_LOW.indexOf(pin);
    if (low >= 0) return `D${low}`;
    const high = D_PINS_HIGH.indexOf(pin);
    if (high >= 0) return `D${high + 8}`;
    const analog = A_PINS.indexOf(pin);
    return analog >= 0 ? `A${analog}` : undefined;
  }
  if (board === "nucleo-f411re") {
    const header = [...NUCLEO_F411RE_PINS.leftPins, ...NUCLEO_F411RE_PINS.rightPins].find((p) => p.gpio === pin);
    if (header) return header.label.split("/")[0];
    if (pin === 45) return "B1";
    // DS10314 LQFP64 pinout: PB11 is not bonded (VCAP_1 takes its pad) and
    // port D has only PD2.
    if (Number.isInteger(pin) && pin >= 0 && pin < 64 && ((pin < 48 && pin !== 27) || pin === 50)) return `P${"ABCD"[pin >>> 4]}${pin & 15}`;
    return undefined;
  }
  const pins = board === "xiao-rp2040" ? XIAO_2040_PINS
    : board === "xiao-rp2350" ? XIAO_2350_PINS
      : { leftPins: PICO_LEFT_PINS, rightPins: PICO_RIGHT_PINS };
  return [...pins.leftPins, ...pins.rightPins].find((p) => p.gpio === pin)?.label;
}
