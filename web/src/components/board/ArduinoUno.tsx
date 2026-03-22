import { LedIndicator } from "../LedIndicator";

interface ArduinoUnoBoardProps {
  ledOn: boolean | undefined;
}

export function ArduinoUnoBoard({ ledOn }: ArduinoUnoBoardProps) {
  return (
    <div className="panel">
      <div className="panel-label">Arduino UNO</div>
      <div
        style={{
          padding: "20px",
          textAlign: "center",
          color: "#ccc",
          fontSize: "14px",
        }}
      >
        <svg
          viewBox="0 0 200 120"
          width="100%"
          style={{ maxWidth: 320, margin: "0 auto", display: "block" }}
        >
          {/* Board outline */}
          <rect
            x="10"
            y="10"
            width="180"
            height="100"
            rx="8"
            fill="#006699"
            stroke="#004466"
            strokeWidth="2"
          />
          {/* Board label */}
          <text
            x="100"
            y="45"
            textAnchor="middle"
            fill="white"
            fontSize="14"
            fontFamily="monospace"
          >
            Arduino UNO
          </text>
          <text
            x="100"
            y="62"
            textAnchor="middle"
            fill="#99ccee"
            fontSize="9"
            fontFamily="monospace"
          >
            ATmega328P @ 16MHz
          </text>
          {/* LED indicator */}
          <circle
            cx="160"
            cy="85"
            r="6"
            fill={ledOn ? "#66ff44" : "#333"}
            stroke="#555"
            strokeWidth="1"
            style={
              ledOn
                ? {
                    filter:
                      "drop-shadow(0 0 6px rgba(0,255,68,0.8)) drop-shadow(0 0 12px rgba(0,255,68,0.4))",
                  }
                : undefined
            }
          />
          <text
            x="160"
            y="100"
            textAnchor="middle"
            fill="#aaa"
            fontSize="7"
            fontFamily="monospace"
          >
            D13
          </text>
        </svg>
        <LedIndicator label="D13 LED" on={ledOn} />
      </div>
    </div>
  );
}
