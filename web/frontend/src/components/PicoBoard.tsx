import { useState, useMemo, useCallback } from "react";
import picoBoardSvgRaw from "../assets/pico-board.svg?raw";

interface PicoBoardProps {
  ledOn: boolean | undefined;
}

// Pin definitions: [physicalPinNumber, label, side, color]
// Colors from twisst poster: green=GPIO, black=GND, red=power, blue=special
type PinColor = "gpio" | "gnd" | "pwr" | "adc" | "sys" | "debug";

interface PinDef {
  pin: number;
  label: string;
  color: PinColor;
}

const LEFT_PINS: PinDef[] = [
  { pin: 1, label: "GP0", color: "gpio" },
  { pin: 2, label: "GP1", color: "gpio" },
  { pin: 3, label: "GND", color: "gnd" },
  { pin: 4, label: "GP2", color: "gpio" },
  { pin: 5, label: "GP3", color: "gpio" },
  { pin: 6, label: "GP4", color: "gpio" },
  { pin: 7, label: "GP5", color: "gpio" },
  { pin: 8, label: "GND", color: "gnd" },
  { pin: 9, label: "GP6", color: "gpio" },
  { pin: 10, label: "GP7", color: "gpio" },
  { pin: 11, label: "GP8", color: "gpio" },
  { pin: 12, label: "GP9", color: "gpio" },
  { pin: 13, label: "GND", color: "gnd" },
  { pin: 14, label: "GP10", color: "gpio" },
  { pin: 15, label: "GP11", color: "gpio" },
  { pin: 16, label: "GP12", color: "gpio" },
  { pin: 17, label: "GP13", color: "gpio" },
  { pin: 18, label: "GND", color: "gnd" },
  { pin: 19, label: "GP14", color: "gpio" },
  { pin: 20, label: "GP15", color: "gpio" },
];

const RIGHT_PINS: PinDef[] = [
  { pin: 40, label: "VBUS", color: "pwr" },
  { pin: 39, label: "VSYS", color: "pwr" },
  { pin: 38, label: "GND", color: "gnd" },
  { pin: 37, label: "3V3_EN", color: "sys" },
  { pin: 36, label: "3V3", color: "pwr" },
  { pin: 35, label: "ADC_VREF", color: "adc" },
  { pin: 34, label: "GP28", color: "adc" },
  { pin: 33, label: "GND", color: "gnd" },
  { pin: 32, label: "GP27", color: "adc" },
  { pin: 31, label: "GP26", color: "adc" },
  { pin: 30, label: "RUN", color: "sys" },
  { pin: 29, label: "GP22", color: "gpio" },
  { pin: 28, label: "GND", color: "gnd" },
  { pin: 27, label: "GP21", color: "gpio" },
  { pin: 26, label: "GP20", color: "gpio" },
  { pin: 25, label: "GP19", color: "gpio" },
  { pin: 24, label: "GP18", color: "gpio" },
  { pin: 23, label: "GND", color: "gnd" },
  { pin: 22, label: "GP17", color: "gpio" },
  { pin: 21, label: "GP16", color: "gpio" },
];

const BOTTOM_PINS: PinDef[] = [
  { pin: 0, label: "SWCLK", color: "debug" },
  { pin: 0, label: "GND", color: "gnd" },
  { pin: 0, label: "SWDIO", color: "debug" },
];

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

export function PicoBoard({ ledOn }: PicoBoardProps) {
  const [showLabels, setShowLabels] = useState(true);

  // Modify the SVG string to reflect LED state
  const boardSvgHtml = useMemo(() => {
    if (ledOn !== true) return picoBoardSvgRaw;

    const glowCircles =
      '<circle cx="251.98" cy="119.74" r="25" fill="rgba(0,255,68,0.12)" />' +
      '<circle cx="251.98" cy="119.74" r="16" fill="rgba(0,255,68,0.25)" />' +
      '<circle cx="251.98" cy="119.74" r="10" fill="rgba(0,255,68,0.5)" />';
    const ledGlow =
      "fill:#66ff99;filter:drop-shadow(0 0 8px rgba(0,255,68,1)) drop-shadow(0 0 18px rgba(0,255,68,0.9)) drop-shadow(0 0 35px rgba(0,255,68,0.6)) drop-shadow(0 0 60px rgba(0,255,68,0.3))";
    return picoBoardSvgRaw.replace(
      '<circle class="cls-20"',
      `${glowCircles}<circle class="cls-20" style="${ledGlow}" r="7"`,
    );
  }, [ledOn]);

  const toggleLabels = useCallback(() => {
    setShowLabels((prev) => !prev);
  }, []);

  // Pin label Y positions: first pin starts at ~61.76 in SVG coords,
  // pins are spaced ~46.59 apart (with some variation for GND/power groups)
  // From the SVG data, left pin pads center at: y ≈ 61.76, 108.37, 154.97, ...
  // The spacing is 46.59 between each pin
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
            {LEFT_PINS.map((p, i) => {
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
            {RIGHT_PINS.map((p, i) => {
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
            {BOTTOM_PINS.map((p, i) => {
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
        {ledOn !== undefined && (
          <div
            className="led-status-text"
            style={{ color: ledOn ? "#00ff44" : "#55556a" }}
          >
            <span>GPIO25 LED: </span>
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
