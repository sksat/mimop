import { useContext } from "react";
import { headerSignal } from "../../devices/busDevices";
import { DevicePins } from "./DevicePins";
import type { GpioSnapshot } from "../../worker/protocol";
import { PIN_COLORS, PIN_TEXT_COLORS, type PinColor } from "./pinColors";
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

export function HeaderPin({ pin: p, gpio, input, x, y, width, height, fontSize, numberSide, tooltip }: HeaderPinProps) {
  const mark = headerSignal(useContext(DevicePins), p.label, p.gpio);
  const labelSize = mark ? Math.min(fontSize, (width - 6) / ((p.label.length + mark.signal.length + 1) * 0.62)) : fontSize;
  const state = readPinState(gpio, p.gpio);
  const active = state.out && state.oe;
  const title = [mark?.reason ?? mark?.signal, tooltip, pinTitle(input, p.gpio, p.label)].filter(Boolean).join(" · ");
  const box = { x, y: y - height / 2, width, height, rx: 4 };
  const left = numberSide === "left";
  return (
    <g data-pin-label={p.label} data-gpio-active={active || undefined}
      pointerEvents={tooltip ? "all" : undefined}
      {...pinButtonProps(input, p.gpio, p.label)}>
      {title && <title>{title}</title>}
      <rect {...box} fill={PIN_COLORS[p.color]} opacity="1" />
      {active && <rect {...box} className="pico-board-gpio-active" fill="rgba(255, 220, 60, 0.55)"
        stroke="#ffd23a" strokeWidth="2" pointerEvents="none" />}
      {mark && <rect {...box} fill="none" stroke={mark.linked ? "#00b87c" : "#ef7622"} strokeWidth={2} />}
      <text x={x + width / 2} y={y + 1} textAnchor="middle" dominantBaseline="middle"
        fill={PIN_TEXT_COLORS[p.color]} fontSize={labelSize} fontFamily="monospace" fontWeight="600">
        {p.label}{mark && <tspan data-linked={String(mark.linked)} fontSize="0.85em"> {mark.signal}</tspan>}
      </text>
      {pinEnabled(input, p.gpio) && <PinBadge level={input?.driven.get(p.gpio!)}
        x={x + width - 5} y={y + 1} textAnchor="end" dominantBaseline="middle" fontSize={fontSize * 0.7} />}
      <AdcBadge millivolts={p.gpio === undefined ? undefined : input?.analogByPin?.get(p.gpio)}
        x={x + 5} y={y + 1} textAnchor="start" fontSize={fontSize * 0.65} />
      {numberSide && p.pin > 0 && <text x={left ? x + width + 4 : x - 4} y={y + 1}
        textAnchor={left ? "end" : "start"} dominantBaseline="middle"
        fill={left ? PIN_TEXT_COLORS[p.color] : "var(--text-primary)"}
        fontSize={Math.round(fontSize * 0.78)} fontFamily="monospace" opacity="1">
        {p.pin}
      </text>}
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
