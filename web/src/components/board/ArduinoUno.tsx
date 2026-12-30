import { BoardButton } from "./BoardButton";
import { D_PINS_LOW, D_PINS_HIGH, A_PINS } from "./pinTables";
import { pinButtonProps, pinEnabled, pinTitle, type BoardInputProps } from "./pinInput";
import { PinBadge } from "./PinBadge";
import { AdcBadge } from "./AdcBadge";
import type { GpioSnapshot } from "../../worker/protocol";

interface ArduinoUnoBoardProps {
  ledOn: boolean | undefined;
  /** UI-6: linear MCU pin output snapshot (PB=0..7, PC=8..14, PD=15..22). */
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

function pinActive(gpio: GpioSnapshot | undefined, mcuPin: number): boolean {
  if (!gpio) return false;
  if (mcuPin >= gpio.pinCount) return false;
  // UI-8 nit (7): `>>> 0` coerce mirrors Renderer.readPinState so both
  // paths interpret the mask as u32. AVR only reaches pin 22 today so
  // this can never actually hit bit 31, but keeping the same shape
  // means future pin-count growth doesn't reintroduce the sign trap.
  const bit = (1 << mcuPin) >>> 0;
  return (gpio.outputLo & bit) !== 0 && (gpio.outputEnableLo & bit) !== 0;
}

export function ArduinoUnoBoard({ ledOn, gpio, input }: ArduinoUnoBoardProps) {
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
        <div className="uno-board-art">
          <svg viewBox="0 0 160 280" width="100%">
            {/* Board body - vertical orientation, USB at top */}
            <rect
              x="6"
              y="6"
              width="148"
              height="268"
              rx="6"
              fill="#00607a"
              stroke="#004d66"
              strokeWidth="1.5"
            />

            {/* USB-B connector at top */}
            <rect x="50" y="0" width="40" height="20" rx="2" fill="#888" />
            <rect x="56" y="2" width="28" height="14" rx="1" fill="#666" />

            {/* DC jack at top-right */}
            <circle cx="138" cy="24" r="9" fill="#444" stroke="#333" />

            {/* Pin headers - left side (digital D0-D7) */}
            {Array.from({ length: 8 }, (_, i) => {
              const active = pinActive(gpio, D_PINS_LOW[i]);
              return (
                <g key={`dl${i}`} {...pinButtonProps(input, D_PINS_LOW[i], `D${i}`)}>
                  {pinTitle(input, D_PINS_LOW[i], `D${i}`) && <title>{pinTitle(input, D_PINS_LOW[i], `D${i}`)}</title>}
                  <rect
                    data-pin-label={`D${i}`}
                    data-gpio-active={active || undefined}
                    x="8"
                    y={50 + i * 16}
                    width="12"
                    height="9"
                    rx="1"
                    fill={active ? "#ffd23a" : "#222"}
                    stroke={active ? "#ffd23a" : "#555"}
                    strokeWidth={active ? "1" : "0.5"}
                  />
                  <text data-pin-name x="22" y={50 + i * 16 + 7} fill="#e8f4f6" fontSize={7}
                    fontFamily="monospace" fontWeight="600" pointerEvents="none">{`D${i}`}</text>
                  {pinEnabled(input, D_PINS_LOW[i]) && (
                    <PinBadge
                      level={input?.driven.get(D_PINS_LOW[i])}
                      x={14}
                      y={50 + i * 16 + 7}
                      textAnchor="middle"
                      fontSize={6}
                  />
                  )}
                </g>
              );
            })}
            {/* Pin headers - left side (digital D8-D13) */}
            {Array.from({ length: 6 }, (_, i) => {
              const active = pinActive(gpio, D_PINS_HIGH[i]);
              return (
                <g key={`dh${i}`} {...pinButtonProps(input, D_PINS_HIGH[i], `D${8 + i}`)}>
                  {pinTitle(input, D_PINS_HIGH[i], `D${8 + i}`) && <title>{pinTitle(input, D_PINS_HIGH[i], `D${8 + i}`)}</title>}
                  <rect
                    data-pin-label={`D${8 + i}`}
                    data-gpio-active={active || undefined}
                    x="8"
                    y={190 + i * 14}
                    width="12"
                    height="9"
                    rx="1"
                    fill={active ? "#ffd23a" : "#222"}
                    stroke={active ? "#ffd23a" : "#555"}
                    strokeWidth={active ? "1" : "0.5"}
                  />
                  <text data-pin-name x="22" y={190 + i * 14 + 7} fill="#e8f4f6" fontSize={7}
                    fontFamily="monospace" fontWeight="600" pointerEvents="none">{`D${8 + i}`}</text>
                  {pinEnabled(input, D_PINS_HIGH[i]) && (
                    <PinBadge
                      level={input?.driven.get(D_PINS_HIGH[i])}
                      x={14}
                      y={190 + i * 14 + 7}
                      textAnchor="middle"
                      fontSize={6}
                  />
                  )}
                </g>
              );
            })}

            {/* Pin headers - right side (analog A0-A5) */}
            {Array.from({ length: 6 }, (_, i) => {
              const active = pinActive(gpio, A_PINS[i]);
              return (
                <g key={`a${i}`} {...pinButtonProps(input, A_PINS[i], `A${i}`)}>
                  {pinTitle(input, A_PINS[i], `A${i}`) && <title>{pinTitle(input, A_PINS[i], `A${i}`)}</title>}
                  <rect
                    data-pin-label={`A${i}`}
                    data-gpio-active={active || undefined}
                    x="140"
                    y={140 + i * 16}
                    width="12"
                    height="9"
                    rx="1"
                    fill={active ? "#ffd23a" : "#222"}
                    stroke={active ? "#ffd23a" : "#555"}
                    strokeWidth={active ? "1" : "0.5"}
                  />
                  <text data-pin-name x="138" y={140 + i * 16 + 7} textAnchor="end" fill="#e8f4f6" fontSize={7}
                    fontFamily="monospace" fontWeight="600" pointerEvents="none">{`A${i}`}</text>
                  {pinEnabled(input, A_PINS[i]) && (
                    <PinBadge
                      level={input?.driven.get(A_PINS[i])}
                      x={146}
                      y={140 + i * 16 + 7}
                      textAnchor="middle"
                      fontSize={6}
                  />
                  )}
                  <AdcBadge millivolts={input?.analogByPin?.get(A_PINS[i])} x={127} y={140 + i * 16 + 5} textAnchor="end" fontSize={6} />
                </g>
              );
            })}
            {/* Pin headers - right side (power) */}
            {Array.from({ length: 6 }, (_, i) => (
              <rect
                key={`p${i}`}
                x="140"
                y={50 + i * 14}
                width="12"
                height="9"
                rx="1"
                fill="#222"
                stroke="#555"
                strokeWidth="0.5"
              />
            ))}

            {/* ATmega328P chip */}
            <rect x="48" y="110" width="50" height="70" rx="2" fill="#222" />
            <circle cx="73" cy="118" r="3" fill="none" stroke="#555" strokeWidth="0.5" />
            <text
              x="73"
              y="147"
              textAnchor="middle"
              fill="#999"
              fontSize="8"
              fontFamily="monospace"
            >
              ATmega
            </text>
            <text
              x="73"
              y="156"
              textAnchor="middle"
              fill="#999"
              fontSize="8"
              fontFamily="monospace"
            >
              328P
            </text>

            {/* Crystal oscillator */}
            <rect x="107" y="100" width="10" height="20" rx="2" fill="#bbb" stroke="#999" strokeWidth="0.5" />
            <text x="112" y="129" textAnchor="middle" fill="#b9d2d8" fontSize="6" fontFamily="monospace">
              16M
            </text>

            {/* Reset button */}
            <BoardButton action="RESET" input={input} box={[52, 85, 14, 10]}>
              <rect x="52" y="85" width="14" height="10" rx="2" fill="#333" stroke="#555" strokeWidth="0.5" />
            </BoardButton>
            <text x="59" y="82" textAnchor="middle" fill="#b9d2d8" fontSize="6" fontFamily="monospace">
              RST
            </text>

            {/* D13 LED */}
            <circle
              cx="120"
              cy="45"
              r="4.5"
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
              x="120"
              y="38"
              textAnchor="middle"
              fill="#b9d2d8"
              fontSize="6"
              fontFamily="monospace"
            >
              L
            </text>

            {/* Power LED */}
            <circle cx="108" cy="45" r="3" fill="#2a4a2a" stroke="#444" strokeWidth="0.5" />
            <text x="108" y="38" textAnchor="middle" fill="#b9d2d8" fontSize="6" fontFamily="monospace">
              ON
            </text>

            {/* Board label */}
            <text
              x="80"
              y="240"
              textAnchor="middle"
              fill="rgba(255,255,255,0.2)"
              fontSize="14"
              fontFamily="monospace"
              fontWeight="bold"
            >
              UNO
            </text>
            <text
              x="80"
              y="255"
              textAnchor="middle"
              fill="rgba(255,255,255,0.12)"
              fontSize="6"
              fontFamily="monospace"
            >
              Arduino
            </text>
          </svg>
        </div>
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
