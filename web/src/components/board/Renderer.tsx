import { useState, useMemo, useCallback } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import { PIN_COLORS, PIN_TEXT_COLORS } from "./pinColors";
import type { PinColor } from "./pinColors";
import { pinButtonProps, pinEnabled, pinTitle, type BoardInputProps } from "./pinInput";
import { PinBadge } from "./PinBadge";
import { AdcBadge } from "./AdcBadge";

interface PinDef {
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

interface PinLayout {
  viewBox: string;
  startY: number;
  spacing: number;
  left: { x: number; width: number };
  right: { x: number; width: number };
  fontSize: number;
  labelHeight: number;
  showPinNumbers: boolean;
  bottom?: {
    y: number;
    startX: number;
    spacing: number;
    width: number;
    fontSize: number;
  };
}

export interface BoardConfig {
  svgRaw: string;
  /**
   * UI-9: stable identifier for *which board art* is on screen, surfaced
   * as `data-board-art` on the container. Boards that share a renderer
   * but not a picture (Pico 1 vs Pico 2) are otherwise indistinguishable
   * from the outside, which makes routing untestable without matching
   * on SVG internals. Optional so ad-hoc configs (tests) can omit it.
   */
  artId?: string;
  resetLabel?: string;
  ledLabel: string;
  leftPins: PinDef[];
  rightPins: PinDef[];
  bottomPins: PinDef[];
  boardBadge?: React.ReactNode;
  buttons?: React.ReactNode;
  pinLayout: PinLayout;
  /** Optional: transform SVG string when LED is on (board-specific glow effects) */
  ledSvgTransform?: (svg: string) => string;
}

interface BoardRendererProps {
  ledOn: boolean | undefined;
  config: BoardConfig;
  /**
   * UI-6: latest GPIO output snapshot from the emulator. When present,
   * each pin whose `PinDef.gpio` bit is set in `outputEnable` gets a
   * highlight overlay (thick yellow border for input mode, brighter
   * fill for output-high). Undefined preserves the pre-UI-6 look.
   */
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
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

export function BoardRenderer({ ledOn, config, gpio, input }: BoardRendererProps) {
  const [showLabels, setShowLabels] = useState(true);
  const layout = config.pinLayout;

  const boardSvgHtml = useMemo(() => {
    if (ledOn !== true || !config.ledSvgTransform) return config.svgRaw;
    return config.ledSvgTransform(config.svgRaw);
  }, [ledOn, config]);

  const toggleLabels = useCallback(() => {
    setShowLabels((prev) => !prev);
  }, []);

  const halfLabelH = layout.labelHeight / 2;
  const pinNumFontSize = Math.round(layout.fontSize * 0.78);

  return (
    <div className="pico-board-container" data-board-art={config.artId}>
      <div className="pico-board-svg-wrapper">
        <div
          className="pico-board-svg"
          dangerouslySetInnerHTML={{ __html: boardSvgHtml }}
        />

        {showLabels && (
          <svg
            className="pico-board-labels"
            viewBox={layout.viewBox}
            preserveAspectRatio="xMidYMid meet"
          >
            {/* Left pin labels */}
            {config.leftPins.map((p, i) => {
              const y = layout.startY + i * layout.spacing;
              const pinState = readPinState(gpio, p.gpio);
              // UI-6: output-high wins over output-mode-only; both raise
              // the rect above the static color with a bright overlay.
              const active = pinState.out && pinState.oe;
              return (
                <g
                  key={`l${i}`}
                  data-pin-label={p.label}
                  data-gpio-active={active || undefined}
                  {...pinButtonProps(input, p.gpio, p.label)}
                >
                  {pinTitle(input, p.gpio, p.label) && <title>{pinTitle(input, p.gpio, p.label)}</title>}
                  <rect
                    x={layout.left.x}
                    y={y - halfLabelH}
                    width={layout.left.width}
                    height={layout.labelHeight}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="1"
                  />
                  {active && (
                    <rect
                      className="pico-board-gpio-active"
                      x={layout.left.x}
                      y={y - halfLabelH}
                      width={layout.left.width}
                      height={layout.labelHeight}
                      rx="4"
                      fill="rgba(255, 220, 60, 0.55)"
                      stroke="#ffd23a"
                      strokeWidth="2"
                      pointerEvents="none"
                    />
                  )}
                  <text
                    x={layout.left.x + layout.left.width / 2}
                    y={y + 1}
                    textAnchor="middle"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize={layout.fontSize}
                    fontFamily="monospace"
                    fontWeight="600"
                  >
                    {p.label}
                  </text>
                  {pinEnabled(input, p.gpio) && (
                    <PinBadge
                      level={input?.driven.get(p.gpio!)}
                      x={layout.left.x + layout.left.width - 5}
                      y={y + 1}
                      textAnchor="end"
                      dominantBaseline="middle"
                      fontSize={layout.fontSize * 0.7}
                    />
                  )}
                  <AdcBadge millivolts={p.gpio === undefined ? undefined : input?.analogByPin?.get(p.gpio)} x={layout.left.x + 5} y={y + 1} textAnchor="start" fontSize={layout.fontSize * 0.65} />
                  {layout.showPinNumbers && p.pin > 0 && (
                    <text
                      x={layout.left.x + layout.left.width + 4}
                      y={y + 1}
                      textAnchor="end"
                      dominantBaseline="middle"
                      fill={PIN_TEXT_COLORS[p.color]}
                      fontSize={pinNumFontSize}
                      fontFamily="monospace"
                      opacity="1"
                    >
                      {p.pin}
                    </text>
                  )}
                </g>
              );
            })}

            {/* Right pin labels */}
            {config.rightPins.map((p, i) => {
              const y = layout.startY + i * layout.spacing;
              const pinState = readPinState(gpio, p.gpio);
              const active = pinState.out && pinState.oe;
              return (
                <g
                  key={`r${i}`}
                  data-pin-label={p.label}
                  data-gpio-active={active || undefined}
                  {...pinButtonProps(input, p.gpio, p.label)}
                >
                  {pinTitle(input, p.gpio, p.label) && <title>{pinTitle(input, p.gpio, p.label)}</title>}
                  <rect
                    x={layout.right.x}
                    y={y - halfLabelH}
                    width={layout.right.width}
                    height={layout.labelHeight}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="1"
                  />
                  {active && (
                    <rect
                      className="pico-board-gpio-active"
                      x={layout.right.x}
                      y={y - halfLabelH}
                      width={layout.right.width}
                      height={layout.labelHeight}
                      rx="4"
                      fill="rgba(255, 220, 60, 0.55)"
                      stroke="#ffd23a"
                      strokeWidth="2"
                      pointerEvents="none"
                    />
                  )}
                  <text
                    x={layout.right.x + layout.right.width / 2}
                    y={y + 1}
                    textAnchor="middle"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize={layout.fontSize}
                    fontFamily="monospace"
                    fontWeight="600"
                  >
                    {p.label}
                  </text>
                  {pinEnabled(input, p.gpio) && (
                    <PinBadge
                      level={input?.driven.get(p.gpio!)}
                      x={layout.right.x + layout.right.width - 5}
                      y={y + 1}
                      textAnchor="end"
                      dominantBaseline="middle"
                      fontSize={layout.fontSize * 0.7}
                    />
                  )}
                  <AdcBadge millivolts={p.gpio === undefined ? undefined : input?.analogByPin?.get(p.gpio)} x={layout.right.x + 5} y={y + 1} textAnchor="start" fontSize={layout.fontSize * 0.65} />
                  {layout.showPinNumbers && p.pin > 0 && (
                    <text
                      x={layout.right.x - 4}
                      y={y + 1}
                      textAnchor="start"
                      dominantBaseline="middle"
                      fill="var(--text-primary)"
                      fontSize={pinNumFontSize}
                      fontFamily="monospace"
                      opacity="1"
                    >
                      {p.pin}
                    </text>
                  )}
                </g>
              );
            })}

            {/* Bottom pin labels */}
            {layout.bottom && config.bottomPins.map((p, i) => {
              const x = layout.bottom!.startX + i * layout.bottom!.spacing;
              return (
                <g key={`b${i}`} data-pin-label={p.gpio === undefined ? undefined : p.label}
                  {...pinButtonProps(input, p.gpio, p.label)}>
                  {pinTitle(input, p.gpio, p.label) && <title>{pinTitle(input, p.gpio, p.label)}</title>}
                  <rect
                    x={x - layout.bottom!.width / 2}
                    y={layout.bottom!.y}
                    width={layout.bottom!.width}
                    height={layout.labelHeight * 0.83}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="1"
                  />
                  <text
                    x={x}
                    y={layout.bottom!.y + layout.labelHeight * 0.42}
                    textAnchor="middle"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize={layout.bottom!.fontSize}
                    fontFamily="monospace"
                    fontWeight="600"
                  >
                    {p.label}
                  </text>
                  {pinEnabled(input, p.gpio) && (
                    <PinBadge level={input?.driven.get(p.gpio!)} x={x} y={layout.bottom!.y - 2}
                      textAnchor="middle" fontSize={layout.bottom!.fontSize} />
                  )}
                </g>
              );
            })}
          </svg>
        )}
      </div>
      <div className="pico-board-footer">
        {config.boardBadge}
        {ledOn !== undefined && (
          <div
            className="led-status-text"
            style={{ color: ledOn ? "var(--led-green-on)" : "var(--text-muted)" }}
          >
            <span>{config.ledLabel}: </span>
            <span>{ledOn ? "ON" : "OFF"}</span>
          </div>
        )}

        {/* One row, so the reset control does not add height to the bounded mobile board. */}
        <div className="pico-board-footer-actions">
          {config.buttons}
          {input?.caps?.reset && <button type="button" className="btn board-reset" disabled={!input.enabled} onClick={input.onReset}>{config.resetLabel ?? "Reset"}</button>}
          <button
            className="btn pico-label-toggle"
            onClick={toggleLabels}
            type="button"
            aria-label={showLabels ? "Hide pin labels" : "Show pin labels"}
          >
            {showLabels ? "Hide Pinout" : "Show Pinout"}
          </button>
        </div>
      </div>
    </div>
  );
}
