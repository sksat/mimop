import { useContext } from "react";
import { headerSignal } from "../../devices/busDevices";
import { DevicePins } from "./DevicePins";
import type { GpioSnapshot } from "../../worker/protocol";
import { PIN_COLORS, PIN_NUMBER_COLORS, PIN_TEXT_COLORS, type PinColor } from "./pinColors";
import { pinButtonProps, pinEnabled, pinTitle, type BoardInputProps } from "./pinInput";
import { PinBadge } from "./PinBadge";
import { AdcBadge } from "./AdcBadge";
import { MomentaryButton } from "../MomentaryButton";

export interface PinDef {
  pin: number;
  label: string;
  color: PinColor;
  /**
   * UI-6: linear MCU pin number for GPIO state lookup, distinct from
   * `pin` (which is the physical header pin number like 1..40 on Pico).
   * Undefined for non-GPIO pins (GND / power / debug). RP2040 boards
   * use 0..29, RP2350 boards 0..47, AVR uses 0..22 (PB=0..7, PC=8..14,
   * PD=15..22 to match `AvrGpio::output_bitmask`).
   */
  gpio?: number;
}

/**
 * UI-6: read a single pin's output-high / output-enable bits from a
 * split-word GPIO snapshot. Uses `Number` arithmetic (not bigint) so
 * this stays cheap on every re-render — pin numbers are always < 64.
 *
 * Returns `{ out: false, oe: false }` when the pin is out of range
 * (pinCount) or the pin is not GPIO (no `gpio` in the PinDef).
 */
function readPinState(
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

interface HeaderPinProps {
  pin: PinDef;
  /** The name to show when a voltage takes some of its room. */
  shortName?: string;
  analogPin?: number;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
  x: number;
  y: number;
  width: number;
  height: number;
  fontSize: number;
  numberSide?: "left" | "right";
  tooltip?: string;
}

/** Advance of the monospace fonts in use, in em. */
const CHAR_WIDTH = 0.62;

function fitFontSize(fontSize: number, chars: number, width: number) {
  return Math.min(fontSize, width / (chars * CHAR_WIDTH));
}

export function HeaderPin({ pin: p, analogPin = p.gpio, shortName = p.label, gpio, input, x, y, width, height, fontSize, numberSide, tooltip }: HeaderPinProps) {
  const mark = headerSignal(useContext(DevicePins), p.label, p.gpio);
  const state = readPinState(gpio, p.gpio);
  const active = state.out && state.oe;
  const title = [mark?.reason ?? mark?.signal, tooltip, pinTitle(input, p.gpio, p.label)].filter(Boolean).join(" · ");
  const pad = 2;
  const small = fontSize * 0.7;
  const slot = (chars: number) => chars * CHAR_WIDTH * small + pad;
  // The pin number has a box of its own between the name and the pad.
  const numberBox = numberSide && p.pin > 0 ? { y: y - height / 2, width: slot(2) + 3 * pad, height, rx: 4 } : undefined;
  const numberX = numberBox && (numberSide === "left" ? x + width - numberBox.width : x);
  if (numberBox) {
    width -= numberBox.width + pad;
    if (numberSide === "right") x += numberBox.width + pad;
  }
  const box = { x, y: y - height / 2, width, height, rx: 4 };
  const millivolts = analogPin === undefined ? undefined : input?.analogByPin?.get(analogPin);
  const level = pinEnabled(input, p.gpio) ? input?.driven.get(p.gpio!) : undefined;
  // The name takes what the voltage and level badges leave.
  let start = x + pad;
  let end = x + width - pad;
  const voltageX = start;
  if (millivolts !== undefined) start += slot(6);
  const levelX = end;
  if (level) end -= slot(1);
  const name = millivolts === undefined ? p.label : shortName;
  const chars = name.length + (mark ? mark.signal.length + 1 : 0);
  return (
    <g data-pin-label={p.label} data-gpio-active={active || undefined}
      pointerEvents={tooltip ? "all" : undefined}
      {...pinButtonProps(input, p.gpio, p.label)}>
      {title && <title>{title}</title>}
      <rect {...box} fill={PIN_COLORS[p.color]} opacity="1" />
      {active && <rect {...box} className="pico-board-gpio-active" fill="rgba(255, 220, 60, 0.55)"
        stroke="#ffd23a" strokeWidth="2" pointerEvents="none" />}
      {mark && <rect {...box} fill="none" stroke={mark.linked ? "#00b87c" : "#ef7622"} strokeWidth={2} />}
      <text data-pin-name x={(start + end) / 2} y={y + 1} textAnchor="middle" dominantBaseline="middle"
        fill={PIN_TEXT_COLORS[p.color]} fontSize={fitFontSize(fontSize, chars, end - start)} fontFamily="monospace" fontWeight="600">
        {name}{mark && <tspan data-linked={String(mark.linked)} fontSize="0.85em"> {mark.signal}</tspan>}
      </text>
      <PinBadge level={level} x={levelX} y={y + 1} textAnchor="end" dominantBaseline="middle" fontSize={small} />
      <AdcBadge millivolts={millivolts} x={voltageX} y={y + 1} textAnchor="start" fontSize={small} />
      {numberBox && <>
        <rect {...numberBox} x={numberX} fill={PIN_NUMBER_COLORS.box} />
        <text data-pin-number x={numberX! + numberBox.width / 2} y={y + 1} textAnchor="middle" dominantBaseline="middle"
          fill={PIN_NUMBER_COLORS.text} fontSize={small} fontFamily="monospace" fontWeight="700">
          {p.pin}
        </text>
      </>}
    </g>
  );
}

export function LedStatus({ label, on, color = "var(--led-green-on)" }: { label: string; on: boolean; color?: string }) {
  return (
    <div className="led-status-text" style={{ color: on ? color : "var(--text-muted)" }}>
      <span>{label}: </span>
      <span>{on ? "ON" : "OFF"}</span>
    </div>
  );
}

export function NucleoButton({ input }: { input?: BoardInputProps }) {
  return input?.caps?.buttons.includes("B1") && input.onButton
    ? <MomentaryButton name="B1" label="B1 (user button)" className="btn" enabled={input.enabled} onButton={input.onButton} />
    : null;
}
