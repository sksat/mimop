import { readPinState } from "./pinState";
import { useContext } from "react";
import { ComponentPins } from "./ComponentPins";
import { headerSignal, wireTarget } from "./headerSignal";
import type { GpioState } from "./pinState";
import { PIN_COLORS, PIN_NUMBER_COLORS, PIN_TEXT_COLORS, type PinColor } from "./pinColors";
import { holdPin, holdPinProps, pinButtonProps, pinEnabled, pinTitle, type BoardInput } from "./pinInput";
import { PinBadge } from "./PinBadge";

export interface PinDef {
  pin: number;
  label: string;
  color: PinColor;
  /** The ADC input that measures this pin through a voltage divider. */
  adc?: { gpio: number; divider: number };
  /**
   * UI-6: linear MCU pin number for GPIO state lookup, distinct from
   * `pin` (which is the physical header pin number like 1..40 on Pico).
   * Undefined for non-GPIO pins (GND / power / debug). RP2040 boards
   * use 0..29, RP2350 boards 0..47, AVR uses 0..22 (PB=0..7, PC=8..14,
   * PD=15..22 to match `AvrGpio::output_bitmask`).
   */
  gpio?: number;
}

interface HeaderPinProps {
  pin: PinDef;
  /** The pin whose ADC channels measure this one, also where the GPIO cannot be driven. */
  analogPin?: number;
  side: "left" | "right";
  gpio?: GpioState;
  input?: BoardInput;
  x: number;
  y: number;
  width: number;
  height: number;
  fontSize: number;
  numberSide?: "left" | "right";
  tooltip?: string;
  /** Where its wire ends, unless that is the outer end of the name. */
  wire?: WirePlace;
}

interface WirePlace {
  x: number;
  y: number;
  side: "left" | "right" | "bottom";
  /** Where a wire that crosses the names next to the edge starts and turns. */
  lead?: readonly (readonly [x: number, y: number])[];
}

/** Marks where the wire of a connected part ends, in the units of the drawing. */
export function WireEnd({ pin, x, y, side, lead }: WirePlace & { pin: string }) {
  return <g data-wire={pin} data-x={x} data-y={y} data-side={side} data-lead={lead?.join(" ")} />;
}

/** Advance of the monospace fonts in use, in em. */
const CHAR_WIDTH = 0.62;

function fitFontSize(fontSize: number, chars: number, width: number) {
  return Math.min(fontSize, width / (chars * CHAR_WIDTH));
}

export function HeaderPin({ pin: p, analogPin = p.gpio ?? p.adc?.gpio, side, gpio, input, x, y, width, height, fontSize, numberSide, tooltip, wire }: HeaderPinProps) {
  const connected = useContext(ComponentPins);
  const mark = headerSignal(connected, p.label, p.gpio);
  const target = wireTarget(connected, p.label, p.gpio);
  const state = readPinState(gpio, p.gpio);
  const active = state.out && state.oe;
  const hold = holdPin(input, p.label);
  const holdTitle = hold && `${p.label}: ${hold.held ? "held low. Click to release" : "click to hold low"}`;
  const title = [holdTitle, mark?.reason ?? mark?.signal, tooltip, pinTitle(input, p.gpio ?? analogPin, p.label, p.gpio === undefined)].filter(Boolean).join(" · ");
  const outer = side === "left" ? x : x + width;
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
  const measured = analogPin === undefined ? undefined : input?.analogByPin?.get(analogPin);
  const millivolts = p.adc && measured !== undefined ? Math.round(measured * p.adc.divider / 100) * 100 : measured;
  // A wired control shows its own state, and its wire would cover the badge.
  const level = hold?.held ? "low" : pinEnabled(input, p.gpio) && !mark?.control ? input?.driven?.get(p.gpio!) : undefined;
  const start = x + pad;
  const end = x + width - pad;
  const name = p.label;
  return (
    <g data-physical={p.pin || undefined} data-pin-label={p.label} data-gpio-active={active || undefined}
      pointerEvents={tooltip ? "all" : undefined}
      {...pinButtonProps(input, p.gpio ?? analogPin, p.label, p.gpio === undefined)}
      {...holdPinProps(input, p.label)}>
      {title && <title>{title}</title>}
      <rect {...box} fill={PIN_COLORS[p.color]} opacity="1" />
      {active && <rect {...box} className="pico-board-gpio-active" fill="rgba(255, 220, 60, 0.55)"
        stroke="#ffd23a" strokeWidth="2" pointerEvents="none" />}
      {mark && <rect {...box} data-linked={mark.linked} fill="none" stroke={mark.linked ? "#00b87c" : "#ef7622"} strokeWidth={2} />}
      <text data-pin-name x={(start + end) / 2} y={y + 1} textAnchor="middle" dominantBaseline="middle"
        fill={PIN_TEXT_COLORS[p.color]} fontSize={fitFontSize(fontSize, name.length, end - start)} fontFamily="monospace" fontWeight="600">
        {name}
      </text>
      {target && <WireEnd pin={target} {...wire ?? { x: outer, y, side }} />}
      <PinBadge level={level} millivolts={millivolts} side={side} x={side === "left" ? x : x + width} y={y} height={height} />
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

export function PixelStatus({ colour }: { colour: string }) {
  return (
    <div className="board-pixel-status" role="img" aria-label={"WS2812: " + colour} title={colour}>
      <span>WS2812: </span>
      <span className="board-pixel-swatch" style={{ backgroundColor: colour }} />
    </div>
  );
}

export function LedStatus({ label, on, color = "var(--run)" }: { label: string; on: boolean; color?: string }) {
  return (
    <div className="led-status-text" style={{ color: on ? color : "var(--muted)" }}>
      <span>{label}: </span>
      <span>{on ? "ON" : "OFF"}</span>
    </div>
  );
}
