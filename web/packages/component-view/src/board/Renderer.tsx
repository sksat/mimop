import { UsbSocket } from "./UsbSocket";
import { ViewOptions } from "./ViewOptions";
import { BoardButton, type SwitchBox } from "./BoardButton";
import { useContext, useState, useMemo, useCallback } from "react";
import type { GpioState } from "./pinState";
import { PIN_COLORS, PIN_TEXT_COLORS } from "./pinColors";
import { pinButtonProps, pinEnabled, pinTitle, type BoardInput } from "./pinInput";
import { PinBadge } from "./PinBadge";
import { ComponentPins } from "./ComponentPins";
import { wireTarget } from "./headerSignal";
import { HeaderPin, LedStatus, PixelStatus, WireEnd, type PinDef } from "./BoardParts";

interface PinColumn {
  x: number;
  width: number;
  startY?: number;
  /** Height of each name, for headers that are not evenly spaced. */
  rows?: readonly number[];
}

interface PinLayout {
  viewBox: string;
  startY: number;
  spacing: number;
  left: PinColumn;
  right: PinColumn;
  fontSize: number;
  labelHeight: number;
  showPinNumbers: boolean;
  bottom?: {
    y: number;
    startX: number;
    spacing: number;
    width: number;
    fontSize: number;
    /** Write the names downwards from their pads, for names longer than the pad pitch. */
    vertical?: boolean;
  };
}

export interface BoardConfig {
  svgRaw?: string;
  /** Takes the place of `svgRaw` for boards drawn as components. */
  art?: React.ReactNode;
  /**
   * UI-9: stable identifier for *which board art* is on screen, surfaced
   * as `data-board-art` on the container. Boards that share a renderer
   * but not a picture (Pico 1 vs Pico 2) are otherwise indistinguishable
   * from the outside, which makes routing untestable without matching
   * on SVG internals. Optional so ad-hoc configs (tests) can omit it.
   */
  artId?: string;
  resetLabel?: string;
  usbBox?: SwitchBox;
  resetBox?: SwitchBox;
  buttons?: { action: string; box: SwitchBox }[];
  ledLabel: string;
  leftPins: PinDef[];
  rightPins: PinDef[];
  bottomPins: PinDef[];
  boardBadge?: React.ReactNode;
  pinLayout: PinLayout;
  /** Optional: transform SVG string when LED is on (board-specific glow effects) */
  ledSvgTransform?: (svg: string) => string;
}

interface BoardRendererProps {
  ledOn?: boolean;
  ledStatuses?: readonly { label: string; on: boolean; color?: string }[];
  config: BoardConfig;
  /**
   * UI-6: latest GPIO output snapshot from the emulator. When present,
   * each pin whose `PinDef.gpio` bit is set in `outputEnable` gets a
   * highlight overlay (thick yellow border for input mode, brighter
   * fill for output-high). Undefined preserves the pre-UI-6 look.
   */
  gpio?: GpioState;
  input?: BoardInput;
}

const OFF = "#000000";
/** The colour of LED `index` in a comma-separated list of components. */
const pixelColour = (pixels: string | undefined, index: number) => {
  const rgb = pixels?.split(",").slice(index * 3, index * 3 + 3);
  return rgb?.length === 3 ? "#" + rgb.map(n => Number(n).toString(16).padStart(2, "0")).join("") : undefined;
};

export function BoardRenderer({ ledOn, ledStatuses, config, gpio, input }: BoardRendererProps) {
  const [showLabels, setShowLabels] = useState(true);
  const layout = config.pinLayout;
  const connected = useContext(ComponentPins);
  const rowY = (side: "left" | "right", i: number) => layout[side].rows?.[i] ?? (layout[side].startY ?? layout.startY) + i * layout.spacing;
  const box = config.resetBox;
  const pixels = gpio?.pixels?.join();
  const pendingReset = (!input || input.pendingReset) && config.artId === "rp-pico";

  const boardSvgHtml = useMemo(() => {
    const raw = config.svgRaw ?? "";
    let pixel = 0;
    const lit = raw.replace(/class="board-pixel"/g, attribute => {
      const colour = pixelColour(pixels, pixel++);
      return colour && colour !== OFF ? `${attribute} style="fill:${colour};filter:drop-shadow(0 0 7px ${colour})"` : attribute;
    });
    return ledOn === true && config.ledSvgTransform ? config.ledSvgTransform(lit) : lit;
  }, [ledOn, config, pixels]);

  const toggleLabels = useCallback(() => {
    setShowLabels((prev) => !prev);
  }, []);

  return (
    <div className="pico-board-container" data-board-art={config.artId}>
      <div className="pico-board-svg-wrapper" data-pinout={showLabels || undefined}>
        {config.art
          ? <div className="pico-board-svg">{config.art}</div>
          : <div className="pico-board-svg" dangerouslySetInnerHTML={{ __html: boardSvgHtml }} />}

        {config.usbBox && input?.onUsbCable && <svg className="reset-overlay" viewBox={layout.viewBox}>
          <UsbSocket input={input} box={config.usbBox} />
        </svg>}
        {config.buttons && (
          <svg className="reset-overlay" viewBox={layout.viewBox}>
            {config.buttons.map(button => <BoardButton key={button.action} {...button} input={input} />)}
          </svg>
        )}
        {box && input?.onReset && (
          <svg className="reset-overlay" viewBox={layout.viewBox}>
            <BoardButton action="RESET" input={input} box={box} />
          </svg>
        )}
        <svg className="wire-ends" viewBox={layout.viewBox} aria-hidden="true">
          {/* Without the names, the wires end at the pads. */}
          {!showLabels && (["left", "right"] as const).flatMap(side =>
            config[side === "left" ? "leftPins" : "rightPins"].map((pin, i) => {
              const target = wireTarget(connected, pin.label, pin.gpio);
              const { x, width } = layout[side];
              return target && <WireEnd key={side + i} pin={target} side={side} x={side === "left" ? x + width : x} y={rowY(side, i)} />;
            }))}
          {layout.bottom && config.bottomPins.map((pin, i) => {
            const target = wireTarget(connected, pin.label, pin.gpio);
            const { y, width, startX, spacing } = layout.bottom!;
            return target && <WireEnd key={i} pin={target} side="bottom" x={startX + i * spacing} y={showLabels ? y + width : y} />;
          })}
        </svg>
        {showLabels && (
          <svg
            className="pico-board-labels"
            viewBox={layout.viewBox}
            preserveAspectRatio="xMidYMid meet"
          >
            {(["left", "right"] as const).map(side =>
              config[side === "left" ? "leftPins" : "rightPins"].map((pin, i) =>
                <HeaderPin side={side} key={side + i} pin={pin} gpio={gpio} input={input}
                  x={layout[side].x} width={layout[side].width}
                  y={rowY(side, i)}
                  height={layout.labelHeight} fontSize={layout.fontSize}
                  numberSide={layout.showPinNumbers ? side : undefined} />
              )
            )}

            {/* Bottom pin labels */}
            {layout.bottom && config.bottomPins.map((p, i) => {
              const x = layout.bottom!.startX + i * layout.bottom!.spacing;
              const { y, width: length, vertical } = layout.bottom!;
              const width = vertical ? layout.labelHeight : length;
              const height = vertical ? length : layout.labelHeight * 0.83;
              const middle = y + height / 2;
              return (
                <g key={`b${i}`} data-pin-label={p.gpio === undefined ? undefined : p.label}
                  {...pinButtonProps(input, p.gpio, p.label)}>
                  {pinTitle(input, p.gpio, p.label) && <title>{pinTitle(input, p.gpio, p.label)}</title>}
                  <rect
                    x={x - width / 2}
                    y={y}
                    width={width}
                    height={height}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="1"
                  />
                  <text
                    data-pin-name
                    x={x}
                    y={middle}
                    transform={vertical ? `rotate(90 ${x} ${middle})` : undefined}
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
                    <g transform={`translate(${x} ${y}) rotate(90)`}>
                      <PinBadge level={input?.driven?.get(p.gpio!)} x={0} y={0} side="left" height={width * 0.8} />
                    </g>
                  )}
                </g>
              );
            })}
          </svg>
        )}
      </div>
      <div className="pico-board-footer">
        <div className="board-status">
          {config.boardBadge}
          {ledStatuses
            ? ledStatuses.map(status => <LedStatus key={status.label} {...status} />)
            : ledOn !== undefined && <LedStatus label={config.ledLabel} on={ledOn} />}
          {gpio?.pixels?.length === 3 && <PixelStatus colour={pixelColour(pixels, 0)!} />}
        </div>

        <ViewOptions>
          {config.resetLabel && (input?.onReset || pendingReset) && (
            <button type="button" className="btn board-reset" style={{ visibility: pendingReset ? "hidden" : undefined }}
              disabled={!input?.enabled} title={input?.disabledReason} onClick={input?.onReset}>{config.resetLabel}</button>
          )}
          {input?.onBootsel && (
            <button type="button" className="btn board-bootsel" aria-label="BOOTSEL mode" disabled={!input.enabled}
              title={input.disabledReason ?? "Reset with BOOTSEL held"} onClick={input.onBootsel}>BOOTSEL<span> mode</span></button>
          )}
          <button
            className="btn pico-label-toggle"
            onClick={toggleLabels}
            type="button"
            aria-label={showLabels ? "Hide pin labels" : "Show pin labels"}
          >
            <span>{showLabels ? "Hide " : "Show "}</span>Pinout
          </button>
        </ViewOptions>
      </div>
    </div>
  );
}
