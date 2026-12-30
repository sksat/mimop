import { Board as BoardDrawing } from "@mimop/component-view";
import { drawingInput, type BoardInputProps } from "../components/board/adapter";
import { BoardPanel } from "../components/board/BoardPanel";
import { EthernetPanel, type EthernetProps } from "../components/EthernetPanel";
import { useCallback, useState } from "react";
import { PinPanel, type Selection } from "../components/board/PinPanel";
import { componentPins } from "../connected/busComponents";
import type { Board } from "../wasm";
import type { GpioSnapshot, LedRgb } from "../session/protocol";

interface BoardAreaProps {
  board: Board;
  ledOn: boolean | undefined;
  ledMask?: number;
  ledRgb: LedRgb | undefined;
  gpio: GpioSnapshot | undefined;
  input?: BoardInputProps;
  ethernet?: EthernetProps & { linkMbps: number };
  specs: Parameters<typeof componentPins>[0];
  componentStatus: Parameters<typeof componentPins>[1];
}

export function BoardArea({
  board, input, specs, componentStatus, ethernet,
  ledOn, ledRgb, ledMask, gpio,
}: BoardAreaProps) {
  const [selection, setSelection] = useState<Selection | { anchor: SVGGElement }>();
  const close = useCallback(() => setSelection(undefined), []);
  return (
    <div className="workbench-sidebar">
      <BoardDrawing id={board} marks={componentPins(specs, componentStatus, board)} state={{ ledOn, ledRgb, ledMask, gpio }}
          jack={ethernet && {
            plugged: ethernet.plugged, mbps: ethernet.linkMbps,
            frames: ethernet.capture.count + ethernet.capture.dropped,
            open: anchor => setSelection({ anchor }),
          }}
          input={input && drawingInput(input, (pin, label, anchor) => setSelection({ pin, label, anchor }))} />
        {selection && !("pin" in selection) && ethernet &&
          <BoardPanel target={selection.anchor} label="Ethernet" close={close}>
            <EthernetPanel {...ethernet} />
          </BoardPanel>}
        {selection && "pin" in selection && input?.enabled && <PinPanel key={selection.pin} selection={selection} board={board}
          input={input} gpio={gpio} close={close} specs={specs} componentStatus={componentStatus} />}
    </div>
  );
}
