import type { BoardInputProps } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import picoWBoardSvgRaw from "../../assets/board-rp-pico-w.svg?raw";
import {
  PICO_LEFT_PINS,
  PICO_PIN_LAYOUT,
  PICO_RIGHT_PINS,
  picoLedTransform,
} from "./picoFamily";

import type { GpioSnapshot } from "../../session/protocol";

interface PicoWBoardProps {
  ledOn: boolean | undefined;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

// Pico W pin layout — the physical pinout is identical to the Pico, so
// the header tables come from `picoFamily` (UI-9). GP23/24/25/29 are
// consumed internally by the CYW43439 but were never on the header
// anyway, so nothing is masked out here. The user LED hangs off the
// CYW43 (WL_GPIO0), not off an RP2040 GPIO.
const PICO_W_CONFIG: BoardConfig = {
  svgRaw: picoWBoardSvgRaw,
  artId: "rp-pico-w",
  usbBox: [360, 0, 130, 110],
  resetLabel: "RUN (reset)",
  ledLabel: "WL_GPIO0 LED",
  ledSvgTransform: picoLedTransform,
  pinLayout: PICO_PIN_LAYOUT,
  leftPins: PICO_LEFT_PINS,
  rightPins: PICO_RIGHT_PINS,
  // Pico W SWD through-holes are internal (between RP2040 and CYW43439),
  // not on the board edge.
  bottomPins: [],
};

export function PicoWBoard({ ledOn, gpio, input }: PicoWBoardProps) {
  return <BoardRenderer ledOn={ledOn} config={PICO_W_CONFIG} gpio={gpio} input={input} />;
}
