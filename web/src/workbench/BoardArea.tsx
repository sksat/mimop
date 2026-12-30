import { BoardPanel } from "../components/board/BoardPanel";
import { EthernetPanel, type EthernetProps } from "../components/EthernetPanel";
import type { JackProps } from "../components/board/Nucleo144Art";
import { NrfDk, XiaoNrf } from "../components/board/Nrf52840";
import { useCallback, useState } from "react";
import { PinPanel, type Selection } from "../components/board/PinPanel";
import { ComponentPins } from "../components/board/ComponentPins";
import { componentPins } from "../connected/busComponents";
import type { Board } from "../wasm";
import type { BoardInputProps } from "../components/board/pinInput";
import { PicoBoard } from "../components/board/Pico";
import { Pico2Board } from "../components/board/Pico2";
import { XiaoBoard } from "../components/board/Xiao";
import { XiaoRp2350Board } from "../components/board/XiaoRp2350";
import { Nucleo144Board } from "../components/board/Nucleo144Board";
import { Nucleo64Board } from "../components/board/Nucleo64Board";
import { BluePillBoard } from "../components/board/BluePillBoard";
import { ArduinoUnoBoard } from "../components/board/ArduinoUno";
import type { GpioSnapshot, LedRgb } from "../session/protocol";

interface BoardArtProps {
  jack?: JackProps;
  board: Board;
  ledOn: boolean | undefined;
  ledMask?: number;
  ledRgb: LedRgb | undefined;
  gpio: GpioSnapshot | undefined;
  input?: BoardInputProps;
}

function BoardArt({ jack, board, ledOn, ledRgb, ledMask, gpio, input }: BoardArtProps) {
  switch (board) {
    case "pico":
      return <PicoBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "pico2":
      return <Pico2Board ledOn={ledOn} gpio={gpio} input={input} />;
    case "xiao-rp2040":
      return <XiaoBoard ledOn={ledOn} ledRgb={ledRgb} gpio={gpio} input={input} />;
    case "arduino-uno":
      return <ArduinoUnoBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "nucleo-h743zi2":
    case "nucleo-h753zi":
      return <Nucleo144Board jack={jack} id={board} ledMask={ledMask} gpio={gpio} input={input} />;
    case "blue-pill":
      return <BluePillBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "nucleo-f411re":
    case "nucleo-l476rg":
    case "nucleo-f446re":
    case "nucleo-g071rb":
      return <Nucleo64Board board={board} ledOn={ledOn} gpio={gpio} input={input} />;
    case "nrf52840-dk":
      return <NrfDk ledMask={ledMask} gpio={gpio} input={input} />;
    case "xiao-nrf52840":
      return <XiaoNrf ledRgb={ledRgb} gpio={gpio} input={input} />;
    case "xiao-ch32x035":
      return <XiaoRp2350Board ch32 ledOn={ledOn} gpio={gpio} input={input} />;
    case "xiao-rp2350":
      return <XiaoRp2350Board ledOn={ledOn} gpio={gpio} input={input} />;
    default: {
      const unhandledBoard: never = board;
      void unhandledBoard;
      return null;
    }
  }
}

interface BoardAreaProps extends Omit<BoardArtProps, "jack"> {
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
      <ComponentPins.Provider value={componentPins(specs, componentStatus, board)}>
        <BoardArt board={board} ledOn={ledOn} ledRgb={ledRgb} ledMask={ledMask} gpio={gpio}
          jack={ethernet && {
            plugged: ethernet.plugged, mbps: ethernet.linkMbps,
            frames: ethernet.capture.count + ethernet.capture.dropped,
            open: anchor => setSelection({ anchor }),
          }}
          input={input && { ...input, onOpen: (pin, label, anchor) => setSelection({ pin, label, anchor }) }} />
        {selection && !("pin" in selection) && ethernet &&
          <BoardPanel target={selection.anchor} label="Ethernet" close={close}>
            <EthernetPanel {...ethernet} />
          </BoardPanel>}
        {selection && "pin" in selection && input?.enabled && <PinPanel key={selection.pin} selection={selection} board={board}
          input={input} gpio={gpio} close={close} specs={specs} componentStatus={componentStatus} />}
      </ComponentPins.Provider>
    </div>
  );
}
