import { useState, useMemo, useCallback } from "react";

type PinColor = "gpio" | "gnd" | "pwr" | "adc" | "sys" | "debug" | "spi" | "i2c" | "uart";

interface PinDef {
  pin: number;
  label: string;
  color: PinColor;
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
}

const PIN_COLORS: Record<PinColor, string> = {
  gpio: "#80bc49",
  gnd: "#363a44",
  pwr: "#e73333",
  adc: "#f5adae",
  sys: "#f9ea32",
  debug: "#cdcccc",
  spi: "#6b8e4e",
  i2c: "#888",
  uart: "#4a9bd9",
};

const PIN_TEXT_COLORS: Record<PinColor, string> = {
  gpio: "#fff",
  gnd: "#fff",
  pwr: "#fff",
  adc: "#222",
  sys: "#222",
  debug: "#222",
  spi: "#fff",
  i2c: "#fff",
  uart: "#fff",
};

export function BoardRenderer({ ledOn, config }: BoardRendererProps) {
  const [showLabels, setShowLabels] = useState(true);
  const layout = config.pinLayout;

  const boardSvgHtml = useMemo(() => {
    if (ledOn !== true || !config.ledSvgTransform) return config.svgRaw;
    return config.ledSvgTransform(config.svgRaw);
  }, [ledOn, config.svgRaw, config.ledSvgTransform]);

  const toggleLabels = useCallback(() => {
    setShowLabels((prev) => !prev);
  }, []);

  const halfLabelH = layout.labelHeight / 2;
  const pinNumFontSize = Math.round(layout.fontSize * 0.78);

  return (
    <div className="pico-board-container">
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
              return (
                <g key={`l${i}`}>
                  <rect
                    x={layout.left.x}
                    y={y - halfLabelH}
                    width={layout.left.width}
                    height={layout.labelHeight}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="0.9"
                  />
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
                  {layout.showPinNumbers && p.pin > 0 && (
                    <text
                      x={layout.left.x + layout.left.width + 4}
                      y={y + 1}
                      textAnchor="end"
                      dominantBaseline="middle"
                      fill={PIN_TEXT_COLORS[p.color]}
                      fontSize={pinNumFontSize}
                      fontFamily="monospace"
                      opacity="0.7"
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
              return (
                <g key={`r${i}`}>
                  <rect
                    x={layout.right.x}
                    y={y - halfLabelH}
                    width={layout.right.width}
                    height={layout.labelHeight}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="0.9"
                  />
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
                  {layout.showPinNumbers && p.pin > 0 && (
                    <text
                      x={layout.right.x - 4}
                      y={y + 1}
                      textAnchor="start"
                      dominantBaseline="middle"
                      fill={PIN_TEXT_COLORS[p.color]}
                      fontSize={pinNumFontSize}
                      fontFamily="monospace"
                      opacity="0.7"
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
                <g key={`b${i}`}>
                  <rect
                    x={x - layout.bottom!.width / 2}
                    y={layout.bottom!.y}
                    width={layout.bottom!.width}
                    height={layout.labelHeight * 0.83}
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="0.9"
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
            style={{ color: ledOn ? "#00ff44" : "#55556a" }}
          >
            <span>{config.ledLabel}: </span>
            <span>{ledOn ? "ON" : "OFF"}</span>
          </div>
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
  );
}
