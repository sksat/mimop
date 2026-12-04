import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import type { GpioSnapshot, LedRgb } from "../../worker/protocol";
import xiaoSvgRaw from "../../assets/board-xiao-rp2040.svg?raw";

interface XiaoBoardProps {
  ledOn: boolean | undefined;
  ledRgb: LedRgb | undefined;
  gpio?: GpioSnapshot;
}

const XIAO_CONFIG: BoardConfig = {
  svgRaw: xiaoSvgRaw,
  artId: "xiao-rp2040",
  ledLabel: "RGB LED",
  pinLayout: {
    viewBox: "0 0 400 260",
    startY: 50,
    spacing: 26,
    left: { x: 6, width: 72 },
    right: { x: 322, width: 72 },
    fontSize: 9,
    labelHeight: 16,
    showPinNumbers: false,
  },
  // XIAO RP2040 D-to-GPIO mapping (from XiaoRp2040Meta::PIN_MAP):
  // D0=GPIO26, D1=GPIO27, D2=GPIO28, D3=GPIO29, D4=GPIO6, D5=GPIO7,
  // D6=GPIO0, D7=GPIO1, D8=GPIO2, D9=GPIO4, D10=GPIO3.
  leftPins: [
    { pin: 1, label: "D0/A0", color: "adc", gpio: 26 },
    { pin: 2, label: "D1/A1", color: "adc", gpio: 27 },
    { pin: 3, label: "D2/A2", color: "adc", gpio: 28 },
    { pin: 4, label: "D3/A3", color: "adc", gpio: 29 },
    { pin: 5, label: "D4/SDA", color: "i2c", gpio: 6 },
    { pin: 6, label: "D5/SCL", color: "i2c", gpio: 7 },
    { pin: 7, label: "D6/TX", color: "uart", gpio: 0 },
  ],
  rightPins: [
    { pin: 14, label: "5V", color: "pwr" },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 12, label: "3V3", color: "pwr" },
    { pin: 11, label: "D10/MOSI", color: "spi", gpio: 3 },
    { pin: 10, label: "D9/MISO", color: "spi", gpio: 4 },
    { pin: 9, label: "D8/SCK", color: "spi", gpio: 2 },
    { pin: 8, label: "D7/RX", color: "uart", gpio: 1 },
  ],
  bottomPins: [],
};

const LED_DEFS = [
  { key: "R", onColor: "#ff4444", offColor: "var(--text-muted)" },
  { key: "G", onColor: "#00ff44", offColor: "var(--text-muted)" },
  { key: "B", onColor: "#4488ff", offColor: "var(--text-muted)" },
] as const;

export function XiaoBoard({ ledOn, ledRgb, gpio }: XiaoBoardProps) {
  const ledStates = ledRgb
    ? [ledRgb.r, ledRgb.g, ledRgb.b]
    : [false, false, false];

  const footer = ledRgb ? (
    <div className="xiao-led-status">
      {LED_DEFS.map((led, i) => (
        <span
          key={led.key}
          className="xiao-led-indicator"
          style={{
            color: ledStates[i] ? led.onColor : led.offColor,
            textShadow: ledStates[i]
              ? `0 0 6px ${led.onColor}, 0 0 12px ${led.onColor}`
              : "none",
          }}
        >
          {led.key}
        </span>
      ))}
    </div>
  ) : undefined;

  return (
    <BoardRenderer
      ledOn={ledOn}
      config={{ ...XIAO_CONFIG, boardBadge: footer }}
      gpio={gpio}
    />
  );
}
