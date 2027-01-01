import { nativeBoard } from "../nativeBoard";
import { outline, Outline, Board as BoardDrawing } from "@sksat/mimop-component-view";
import { drawingInput, drawingState, type BoardInputProps } from "../components/board/adapter";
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

export function BoardArea(props: BoardAreaProps) {
  const { board, input, specs, componentStatus, ethernet, gpio } = props;
  const native = nativeBoard(board);
  const Drawing = native ? Outline : BoardDrawing;
  const [selection, setSelection] = useState<Selection | { anchor: SVGGElement }>();
  const close = useCallback(() => setSelection(undefined), []);
  return (
    <div className="workbench-sidebar">
      <Drawing view={native ? outline(board,native.inventory.pins,native.inventory.leds,native.buttons) : undefined!} id={board} marks={componentPins(specs, componentStatus, board)} state={drawingState(props)}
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
