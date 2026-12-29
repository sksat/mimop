import { useMemo } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import type { BoardInputProps } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import { NUCLEO64_PROFILES } from "./nucleo64";
import { NucleoButton } from "./BoardParts";
import { Nucleo64Art, NUCLEO64_VIEW } from "./Nucleo64Art";

const layout = {
  resetLabel: "RESET",
  pinLayout: {
    viewBox: NUCLEO64_VIEW,
    // Both columns end at A5 and D0, as the headers do. The names need more room than the 2.54 mm pitch.
    startY: 166,
    spacing: 16.8,
    left: { x: 3, width: 86, startY: 233.2 },
    right: { x: 311, width: 86 },
    fontSize: 14,
    labelHeight: 15.8,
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
    art: <Nucleo64Art profile={profile} on={ledOn === true} />,
    ledLabel: profile.ledLabel,
    boardBadge: <div className="board-badge">{profile.boardName}</div>,
    buttons: <NucleoButton input={input} />,
  }), [board, profile, input, ledOn]);
  return <BoardRenderer ledOn={ledOn} gpio={gpio} input={input} config={config} />;
}
