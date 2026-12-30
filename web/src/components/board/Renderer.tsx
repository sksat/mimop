import { BoardButton } from "./BoardButton";
import { useState, useMemo, useCallback } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import { PIN_COLORS, PIN_TEXT_COLORS } from "./pinColors";
import { pinButtonProps, pinEnabled, pinTitle, type BoardInputProps } from "./pinInput";
import { PinBadge } from "./PinBadge";
import { HeaderPin, LedStatus, type PinDef } from "./BoardParts";

interface PinLayout {
  viewBox: string;
  startY: number;
  spacing: number;
  left: { x: number; width: number; startY?: number };
  right: { x: number; width: number; startY?: number };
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
  resetBox?: [x: number, y: number, width: number, height: number];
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

export function BoardRenderer({ ledOn, config, gpio, input }: BoardRendererProps) {
  const [showLabels, setShowLabels] = useState(true);
  const layout = config.pinLayout;
  const box = config.resetBox;
  const pendingReset = !input && config.artId === "rp-pico";

  const boardSvgHtml = useMemo(() => {
    const raw = config.svgRaw ?? "";
    if (ledOn !== true || !config.ledSvgTransform) return raw;
    return config.ledSvgTransform(raw);
  }, [ledOn, config]);

  const toggleLabels = useCallback(() => {
    setShowLabels((prev) => !prev);
  }, []);

  return (
    <div className="pico-board-container" data-board-art={config.artId}>
      <div className="pico-board-svg-wrapper" data-pinout={showLabels || undefined}>
        {config.art
          ? <div className="pico-board-svg">{config.art}</div>
          : <div className="pico-board-svg" dangerouslySetInnerHTML={{ __html: boardSvgHtml }} />}

        {box && input?.caps?.reset && (
          <svg className="reset-overlay" viewBox={layout.viewBox}>
            <BoardButton action="RESET" input={input}>
              <rect x={box[0]} y={box[1]} width={box[2]} height={box[3]} fill="transparent" />
            </BoardButton>
          </svg>
        )}
        {showLabels && (
          <svg
            className="pico-board-labels"
            viewBox={layout.viewBox}
            preserveAspectRatio="xMidYMid meet"
          >
            {(["left", "right"] as const).map(side =>
              config[side === "left" ? "leftPins" : "rightPins"].map((pin, i) =>
                <HeaderPin key={side + i} pin={pin} gpio={gpio} input={input}
                  x={layout[side].x} width={layout[side].width}
                  y={(layout[side].startY ?? layout.startY) + i * layout.spacing}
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
                    <PinBadge level={input?.driven.get(p.gpio!)} x={x} y={y - 2}
                      textAnchor="middle" fontSize={layout.bottom!.fontSize} />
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
          {ledOn !== undefined && <LedStatus label={config.ledLabel} on={ledOn} />}
        </div>

        <div className="pico-board-footer-actions">
          {config.resetLabel && (input?.caps?.reset || pendingReset) && (
            <button type="button" className="btn board-reset" style={{ visibility: pendingReset ? "hidden" : undefined }}
              disabled={!input?.enabled} title={input?.disabledReason} onClick={input?.onReset}>{config.resetLabel}</button>
          )}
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
