import { Outline } from "./Outline";
import type { BoardView } from "./view.js";
import type { JackProps } from "./Nucleo144Art.js";
import { NrfDk, XiaoNrf } from "./Nrf52840";
import { ComponentPins } from "./ComponentPins";
import { PicoBoard } from "./Pico";
import { Pico2Board } from "./Pico2";
import { XiaoBoard } from "./Xiao";
import { XiaoRp2350Board } from "./XiaoRp2350";
import { Nucleo144Board } from "./Nucleo144Board";
import { Nucleo64Board } from "./Nucleo64Board";
import { BluePillBoard } from "./BluePillBoard";
import { ArduinoUnoBoard } from "./ArduinoUno";
import { EdgeBoard } from "./EdgeBoard";
import { PicoWBoard } from "./PicoW";
import type { BoardId } from "./catalog.js";
import type { BoardInput } from "./pinInput.js";
import type { PinMark } from "./headerSignal.js";
import type { GpioState, LedRgb } from "./pinState.js";

export interface BoardState {
  gpio?: GpioState;
  ledOn?: boolean;
  ledMask?: number;
  ledRgb?: LedRgb;
  displayOn?: boolean;
}

type Props = ({id:BoardId;view?:BoardView}|{id?:never;view:BoardView}) & {
  state?: BoardState;
  input?: BoardInput;
  jack?: JackProps;
  marks?: ReadonlyMap<string, PinMark>;
}

export function Board({ marks, ...props }: Props) {
  return <ComponentPins.Provider value={marks ?? new Map()}>
    {props.view ? <Outline {...props} view={props.view}/> : <BoardArt {...props} />}
  </ComponentPins.Provider>;
}

function BoardArt({ jack, id: board, state: { ledOn, ledRgb, ledMask, gpio } = {}, input }: Props) {
  if (!board) return null;
  switch (board) {
    case "pico-w":
      return <PicoWBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "pico":
      return <PicoBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "pico2":
      return <Pico2Board ledOn={ledOn} gpio={gpio} input={input} />;
    case "xiao-rp2040":
      return <XiaoBoard ledOn={ledOn} ledRgb={ledRgb} gpio={gpio} input={input} />;
    case "arduino-nano":
      return <EdgeBoard id={board} ledOn={ledOn} gpio={gpio} input={input} />;
    case "nrf52840-dongle":
      return <EdgeBoard id={board} ledMask={ledMask} gpio={gpio} input={input} />;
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
