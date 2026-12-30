import type { GpioSnapshot } from "../../session/protocol";
import type { BoardInputProps } from "./pinInput";
import { BoardRenderer, type BoardConfig } from "./Renderer";
import { BLUE_PILL } from "./bluePill";
import svgRaw from "../../assets/board-blue-pill.svg?raw";

const config: BoardConfig = {
  ...BLUE_PILL.pins,
  artId: "blue-pill",
  usbBox: [200, 5, 70, 49],
  boardBadge: <div className="board-badge">{BLUE_PILL.boardName}</div>,
  resetBox: [145, 390, 46, 46],
  ledLabel: "PC13",
  svgRaw,
  ledSvgTransform: (svg) => svg.replace('class="blue-pill-led"', 'class="blue-pill-led" style="fill:#a8ff78;filter:drop-shadow(0 0 8px #4dff5b)"'),
  pinLayout: {
    viewBox: "0 0 400 520",
    startY: 44,
    spacing: 22,
    left: { x: 3, width: 92 },
    right: { x: 305, width: 92 },
    bottom: { y: 497, startX: 158, spacing: 28, width: 27, fontSize: 13 },
    fontSize: 15,
    labelHeight: 20,
    showPinNumbers: false,
  },
};

export function BluePillBoard(props: { ledOn: boolean | undefined; gpio?: GpioSnapshot; input?: BoardInputProps }) {
  return <BoardRenderer {...props} config={config} />;
}
