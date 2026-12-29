import { useMemo } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import type { BoardInputProps } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import { NUCLEO64_PROFILES } from "./nucleo64";
import { NucleoButton } from "./BoardParts";
import svgRaw from "../../assets/board-nucleo-64.svg?raw";

const layout = {
  resetLabel: "RESET",
  ledSvgTransform: (svg) => svg.replace('class="nucleo-ld2"', 'class="nucleo-ld2" style="fill:#a8ff78;filter:drop-shadow(0 0 8px #4dff5b)"'),
  pinLayout: {
    viewBox: "0 0 400 520",
    startY: 156,
    spacing: 19,
    left: { x: 3, width: 86 },
    right: { x: 311, width: 86 },
    fontSize: 14,
    labelHeight: 18,
    showPinNumbers: false,
  },
  bottomPins: [],
} satisfies Partial<BoardConfig>;

export interface Nucleo64BoardProps {
  ledOn: boolean | undefined;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

export function Nucleo64Board({ board, ledOn, gpio, input }: Nucleo64BoardProps & { board: keyof typeof NUCLEO64_PROFILES }) {
  const profile = NUCLEO64_PROFILES[board];
  const config = useMemo<BoardConfig>(() => ({
    ...layout,
    ...profile.pins,
    artId: board,
    svgRaw: svgRaw
      .replace("{{boardName}}", profile.boardName)
      .replace("{{mcuName}}", profile.mcuName)
      .replace("{{coreName}}", profile.coreName)
      .replace("{{usbLabel}}", profile.usbLabel)
      .replace("{{ledLabel}}", profile.ledLabel)
      .replace("{{silkscreen}}", profile.silkscreen),
    ledLabel: profile.ledLabel,
    boardBadge: <div className="board-badge">{profile.boardName}</div>,
    buttons: <NucleoButton input={input} />,
  }), [board, profile, input]);
  return <BoardRenderer ledOn={ledOn} gpio={gpio} input={input} config={config} />;
}
