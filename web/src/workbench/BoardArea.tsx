import { NrfDk, XiaoNrf } from "../components/board/Nrf52840";
import { useCallback, useState } from "react";
import { PinPanel, type Selection } from "../components/board/PinPanel";
import { DevicePins } from "../components/board/DevicePins";
import { devicePins } from "../devices/busDevices";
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
import type { GpioSnapshot, LedRgb } from "../worker/protocol";

interface BoardArtProps {
  board: Board;
  ledOn: boolean | undefined;
  ledMask?: number;
  ledRgb: LedRgb | undefined;
  gpio: GpioSnapshot | undefined;
  input?: BoardInputProps;
}

function BoardArt({ board, ledOn, ledRgb, ledMask, gpio, input }: BoardArtProps) {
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
      return <Nucleo144Board id={board} ledMask={ledMask} gpio={gpio} input={input} />;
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

interface BoardAreaProps extends BoardArtProps {
  specs: Parameters<typeof devicePins>[0];
  devices: Parameters<typeof devicePins>[1];
}

export function BoardArea({
  board, input, specs, devices,
  ledOn, ledRgb, ledMask, gpio,
}: BoardAreaProps) {
  const [selection, setSelection] = useState<Selection>();
  const close = useCallback(() => setSelection(undefined), []);
  return (
    <div className="workbench-sidebar">
      <DevicePins.Provider value={devicePins(specs, devices, board)}>
        <BoardArt board={board} ledOn={ledOn} ledRgb={ledRgb} ledMask={ledMask} gpio={gpio}
          input={input && { ...input, onOpen: (pin, label, anchor) => setSelection({ pin, label, anchor }) }} />
        {selection && input?.enabled && <PinPanel key={selection.pin} selection={selection} board={board}
          input={input} gpio={gpio} close={close} specs={specs} devices={devices} />}
      </DevicePins.Provider>
    </div>
  );
}
