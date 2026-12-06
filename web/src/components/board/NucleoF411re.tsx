import { useMemo } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import type { BoardInputProps } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import { NUCLEO_F411RE_PINS } from "./pinTables";
import { MomentaryButton } from "../MomentaryButton";
import svgRaw from "../../assets/board-nucleo-f411re.svg?raw";

const config: BoardConfig = {
  svgRaw,
  artId: "nucleo-f411re",
  resetLabel: "RESET",
  ledLabel: "LD2",
  ledSvgTransform: (svg) => svg.replace('class="nucleo-ld2"', 'class="nucleo-ld2" style="fill:#a8ff78;filter:drop-shadow(0 0 8px #4dff5b)"'),
  pinLayout: {
    viewBox: "0 0 400 520",
    startY: 156,
    spacing: 19,
    left: { x: 3, width: 86 },
    right: { x: 311, width: 86 },
    fontSize: 9,
    labelHeight: 16,
    showPinNumbers: false,
  },
  // CN6/CN8 run down the left; CN5 and CN9 run down the right.
  leftPins: NUCLEO_F411RE_PINS.leftPins,
  rightPins: NUCLEO_F411RE_PINS.rightPins,
  bottomPins: [],
  boardBadge: <div className="board-badge">ST Nucleo-F411RE</div>,
};

export function NucleoF411reBoard({ ledOn, gpio, input }: {
  ledOn: boolean | undefined;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}) {
  const hasB1 = input?.caps?.buttons.includes("B1") ?? false;
  const enabled = input?.enabled ?? false;
  const onButton = input?.onButton;
  const buttonConfig = useMemo<BoardConfig>(() => ({
    ...config,
    buttons: hasB1 && onButton
      ? <MomentaryButton name="B1" label="B1 (user button)" className="btn" enabled={enabled} onButton={onButton} />
      : undefined,
  }), [hasB1, enabled, onButton]);
  return <BoardRenderer ledOn={ledOn} gpio={gpio} input={input} config={buttonConfig} />;
}
