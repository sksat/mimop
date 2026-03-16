import { useState, useMemo, useCallback } from "react";

// Pin definitions: [physicalPinNumber, label, side, color]
// Colors from twisst poster: green=GPIO, black=GND, red=power, blue=special
type PinColor = "gpio" | "gnd" | "pwr" | "adc" | "sys" | "debug";

interface PinDef {
  pin: number;
  label: string;
  color: PinColor;
}

export interface BoardConfig {
  /** Raw SVG string for the board */
  svgRaw: string;
  /** Label shown for the LED status (e.g. "GPIO25 LED" or "WL_GPIO0 LED") */
  ledLabel: string;
  /** Left pin definitions (top to bottom) */
  leftPins: PinDef[];
  /** Right pin definitions (top to bottom) */
  rightPins: PinDef[];
  /** Bottom debug pin definitions (left to right) */
  bottomPins: PinDef[];
  /** Optional badge rendered below the board (e.g. "CYW43439 WiFi + BLE") */
  boardBadge?: React.ReactNode;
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
};

const PIN_TEXT_COLORS: Record<PinColor, string> = {
  gpio: "#fff",
  gnd: "#fff",
  pwr: "#fff",
  adc: "#222",
  sys: "#222",
  debug: "#222",
};

export function BoardRenderer({ ledOn, config }: BoardRendererProps) {
  const [showLabels, setShowLabels] = useState(true);

  // Modify the SVG string to reflect LED state
  const boardSvgHtml = useMemo(() => {
    if (ledOn !== true) return config.svgRaw;

    const glowCircles =
      '<circle cx="251.98" cy="119.74" r="25" fill="rgba(0,255,68,0.12)" />' +
      '<circle cx="251.98" cy="119.74" r="16" fill="rgba(0,255,68,0.25)" />' +
      '<circle cx="251.98" cy="119.74" r="10" fill="rgba(0,255,68,0.5)" />';
    const ledGlow =
      "fill:#66ff99;filter:drop-shadow(0 0 8px rgba(0,255,68,1)) drop-shadow(0 0 18px rgba(0,255,68,0.9)) drop-shadow(0 0 35px rgba(0,255,68,0.6)) drop-shadow(0 0 60px rgba(0,255,68,0.3))";
    return config.svgRaw.replace(
      '<circle class="cls-20"',
      `${glowCircles}<circle class="cls-20" style="${ledGlow}" r="7"`,
    );
  }, [ledOn, config.svgRaw]);

  const toggleLabels = useCallback(() => {
    setShowLabels((prev) => !prev);
  }, []);

  // Pin label Y positions: first pin starts at ~61.76 in SVG coords,
  // pins are spaced ~46.59 apart
  const pinStartY = 61.76;
  const pinSpacing = 46.59;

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
            viewBox="0 0 720 1000"
            preserveAspectRatio="xMidYMid meet"
          >
            {/* Left pin labels */}
            {config.leftPins.map((p, i) => {
              const y = pinStartY + i * pinSpacing;
              return (
                <g key={`l${i}`}>
                  <rect
                    x="20"
                    y={y - 12}
                    width="128"
                    height="24"
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="0.9"
                  />
                  <text
                    x="84"
                    y={y + 1}
                    textAnchor="middle"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize="14"
                    fontFamily="monospace"
                    fontWeight="600"
                  >
                    {p.label}
                  </text>
                  <text
                    x="152"
                    y={y + 1}
                    textAnchor="end"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize="11"
                    fontFamily="monospace"
                    opacity="0.7"
                  >
                    {p.pin}
                  </text>
                </g>
              );
            })}

            {/* Right pin labels */}
            {config.rightPins.map((p, i) => {
              const y = pinStartY + i * pinSpacing;
              return (
                <g key={`r${i}`}>
                  <rect
                    x="573"
                    y={y - 12}
                    width="128"
                    height="24"
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="0.9"
                  />
                  <text
                    x="637"
                    y={y + 1}
                    textAnchor="middle"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize="14"
                    fontFamily="monospace"
                    fontWeight="600"
                  >
                    {p.label}
                  </text>
                  <text
                    x="569"
                    y={y + 1}
                    textAnchor="start"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize="11"
                    fontFamily="monospace"
                    opacity="0.7"
                  >
                    {p.pin}
                  </text>
                </g>
              );
            })}

            {/* Bottom debug pin labels */}
            {config.bottomPins.map((p, i) => {
              const x = 314 + i * 47;
              return (
                <g key={`b${i}`}>
                  <rect
                    x={x - 20}
                    y="978"
                    width="40"
                    height="20"
                    rx="4"
                    fill={PIN_COLORS[p.color]}
                    opacity="0.9"
                  />
                  <text
                    x={x}
                    y="990"
                    textAnchor="middle"
                    dominantBaseline="middle"
                    fill={PIN_TEXT_COLORS[p.color]}
                    fontSize="9"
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
