import { XIAO_2040_PINS } from "./pinTables";
import type { BoardInput } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import type { GpioState, LedRgb } from "./pinState";
import xiaoSvgRaw from "./assets/board-xiao-rp2040.svg?raw";

interface XiaoBoardProps {
  ledOn: boolean | undefined;
  ledRgb: LedRgb | undefined;
  gpio?: GpioState;
  input?: BoardInput;
}

const XIAO_CONFIG: BoardConfig = {
  svgRaw: xiaoSvgRaw,
  artId: "xiao-rp2040",
  usbBox: [200, 1, 100, 96],
  resetBox: [130, 230, 40, 28],
  buttons: [{ action: "bootsel", box: [230, 230, 40, 28] }],
  ledLabel: "RGB LED",
  pinLayout: {
    viewBox: "0 0 400 268",
    startY: 58,
    spacing: 28.75,
    left: { x: 3, width: 92 },
    right: { x: 305, width: 92 },
    fontSize: 16,
    labelHeight: 23,
    showPinNumbers: false,
  },
  // XIAO RP2040 D-to-GPIO mapping (from XiaoRp2040Meta::PIN_MAP):
  // D0=GPIO26, D1=GPIO27, D2=GPIO28, D3=GPIO29, D4=GPIO6, D5=GPIO7,
  // D6=GPIO0, D7=GPIO1, D8=GPIO2, D9=GPIO4, D10=GPIO3.
  leftPins: XIAO_2040_PINS.leftPins,
  rightPins: XIAO_2040_PINS.rightPins,
  bottomPins: [],
};

const LED_DEFS = [
  { key: "R", onColor: "#ff4444", offColor: "#421919" },
  { key: "G", onColor: "#00ff44", offColor: "#123b1e" },
  { key: "B", onColor: "#4488ff", offColor: "#172947" },
] as const;

export function XiaoBoard({ ledOn, ledRgb, gpio, input }: XiaoBoardProps) {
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
      gpio={gpio} input={input}
    />
  );
}
