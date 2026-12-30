import type { GpioSnapshot } from "../../session/protocol";

/**
 * UI-6: read a single pin's output-high / output-enable bits from a
 * split-word GPIO snapshot. Uses `Number` arithmetic (not bigint) so
 * this stays cheap on every re-render — pin numbers are always < 64.
 *
 * Returns `{ out: false, oe: false }` when the pin is out of range
 * (pinCount) or the pin is not GPIO (no `gpio` in the PinDef).
 */
export function readPinState(
  gpio: GpioSnapshot | undefined,
  gpioNum: number | undefined,
): { out: boolean; oe: boolean } {
  if (gpio === undefined || gpioNum === undefined) return { out: false, oe: false };
  if (gpioNum >= gpio.pinCount) return { out: false, oe: false };
  // UI-8 nit (7): `1 << 31` in JS produces the signed int32 sentinel
  // `-2147483648`. Bitwise-AND against another number preserves the
  // bit pattern, so the branch is *correct* today — but a stray
  // Number.isSafeInteger / positivity check anywhere downstream
  // would silently misclassify GPIO 31. `>>> 0` coerces to the u32
  // interpretation up-front, matching the u32 payload emitted by
  // `WebSystem::gpio_snapshot_json`.
  if (gpioNum < 32) {
    const bit = (1 << gpioNum) >>> 0;
    return {
      out: (gpio.outputLo & bit) !== 0,
      oe: (gpio.outputEnableLo & bit) !== 0,
    };
  }
  const bit = (1 << (gpioNum - 32)) >>> 0;
  return {
    out: ((gpio.outputHi ?? 0) & bit) !== 0,
    oe: ((gpio.outputEnableHi ?? 0) & bit) !== 0,
  };
}
