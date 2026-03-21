import type { BoardConfig } from "./BoardRenderer";
import { BoardRenderer } from "./BoardRenderer";
import xiaoSvgRaw from "../assets/board-xiao-rp2040.svg?raw";

interface XiaoBoardProps {
  ledOn: boolean | undefined;
}

const XIAO_CONFIG: BoardConfig = {
  svgRaw: xiaoSvgRaw,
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
  leftPins: [
    { pin: 1, label: "D0/A0", color: "adc" },
    { pin: 2, label: "D1/A1", color: "adc" },
    { pin: 3, label: "D2/A2", color: "adc" },
    { pin: 4, label: "D3/A3", color: "adc" },
    { pin: 5, label: "D4/SDA", color: "i2c" },
    { pin: 6, label: "D5/SCL", color: "i2c" },
    { pin: 7, label: "D6/TX", color: "uart" },
  ],
  rightPins: [
    { pin: 14, label: "5V", color: "pwr" },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 12, label: "3V3", color: "pwr" },
    { pin: 11, label: "D10/MOSI", color: "spi" },
    { pin: 10, label: "D9/MISO", color: "spi" },
    { pin: 9, label: "D8/SCK", color: "spi" },
    { pin: 8, label: "D7/RX", color: "uart" },
  ],
  bottomPins: [],
};

export function XiaoBoard({ ledOn }: XiaoBoardProps) {
  return <BoardRenderer ledOn={ledOn} config={XIAO_CONFIG} />;
}
