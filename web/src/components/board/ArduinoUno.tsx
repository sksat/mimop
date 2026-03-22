interface ArduinoUnoBoardProps {
  ledOn: boolean | undefined;
}

export function ArduinoUnoBoard({ ledOn }: ArduinoUnoBoardProps) {
  return (
    <div className="panel">
      <div className="panel-label">Board</div>
      <div
        style={{
          padding: "16px",
          display: "flex",
          flexDirection: "column",
          gap: 12,
        }}
      >
        <svg viewBox="0 0 240 140" width="100%" style={{ maxWidth: 360 }}>
          {/* Board body */}
          <rect
            x="4"
            y="4"
            width="232"
            height="132"
            rx="6"
            fill="#00607a"
            stroke="#004d66"
            strokeWidth="1.5"
          />
          {/* USB connector */}
          <rect x="0" y="40" width="18" height="36" rx="2" fill="#888" />
          {/* DC jack */}
          <circle cx="226" cy="30" r="10" fill="#444" stroke="#333" />
          {/* Pin headers - digital */}
          {Array.from({ length: 14 }, (_, i) => (
            <rect
              key={`d${i}`}
              x={30 + i * 14}
              y="6"
              width="8"
              height="12"
              rx="1"
              fill="#222"
              stroke="#555"
              strokeWidth="0.5"
            />
          ))}
          {/* Pin headers - analog */}
          {Array.from({ length: 6 }, (_, i) => (
            <rect
              key={`a${i}`}
              x={86 + i * 14}
              y="122"
              width="8"
              height="12"
              rx="1"
              fill="#222"
              stroke="#555"
              strokeWidth="0.5"
            />
          ))}
          {/* ATmega328P chip */}
          <rect x="80" y="50" width="56" height="46" rx="2" fill="#222" />
          <text
            x="108"
            y="70"
            textAnchor="middle"
            fill="#aaa"
            fontSize="6"
            fontFamily="monospace"
          >
            ATmega328P
          </text>
          <text
            x="108"
            y="80"
            textAnchor="middle"
            fill="#888"
            fontSize="5"
            fontFamily="monospace"
          >
            16 MHz
          </text>
          {/* Board label */}
          <text
            x="180"
            y="75"
            textAnchor="middle"
            fill="rgba(255,255,255,0.25)"
            fontSize="11"
            fontFamily="monospace"
            fontWeight="bold"
          >
            UNO
          </text>
          {/* D13 LED */}
          <circle
            cx="198"
            cy="56"
            r="4"
            fill={ledOn ? "#66ff44" : "#2a2a2a"}
            stroke={ledOn ? "#44cc22" : "#444"}
            strokeWidth="0.8"
            style={
              ledOn
                ? {
                    filter:
                      "drop-shadow(0 0 4px rgba(0,255,68,0.9)) drop-shadow(0 0 10px rgba(0,255,68,0.5))",
                  }
                : undefined
            }
          />
          <text
            x="198"
            y="66"
            textAnchor="middle"
            fill="#777"
            fontSize="5"
            fontFamily="monospace"
          >
            L
          </text>
        </svg>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12,
            fontFamily: "monospace",
            color: "#aaa",
          }}
        >
          <div
            style={{
              width: 10,
              height: 10,
              borderRadius: "50%",
              backgroundColor: ledOn ? "#0f0" : "#333",
              border: "1px solid #555",
              boxShadow: ledOn ? "0 0 6px #0f0" : "none",
              transition: "background-color 0.15s, box-shadow 0.15s",
              flexShrink: 0,
            }}
          />
          <span>D13 LED {ledOn === undefined ? "" : ledOn ? "ON" : "OFF"}</span>
        </div>
      </div>
    </div>
  );
}
