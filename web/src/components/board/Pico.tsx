import type { BoardInputProps } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import picoBoardSvgRaw from "../../assets/board-rp-pico.svg?raw";
import {
  PICO_DEBUG_PAD_LAYOUT,
  PICO_DEBUG_PINS,
  PICO_LEFT_PINS,
  PICO_PIN_LAYOUT,
  PICO_RIGHT_PINS,
  picoLedTransform,
} from "./picoFamily";

import type { GpioSnapshot } from "../../worker/protocol";

interface PicoBoardProps {
  ledOn: boolean | undefined;
  /** UI-6: real-time GPIO output snapshot (optional; overlay disabled when undefined). */
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

// UI-9: the 40-pin header tables, the label geometry and the LED glow
// transform are shared with the Pico W and the Pico 2 — see `picoFamily`.
const PICO_CONFIG: BoardConfig = {
  svgRaw: picoBoardSvgRaw,
  artId: "rp-pico",
  resetLabel: "RUN (reset)",
  ledLabel: "GPIO25 LED",
  ledSvgTransform: picoLedTransform,
  pinLayout: { ...PICO_PIN_LAYOUT, bottom: PICO_DEBUG_PAD_LAYOUT },
  leftPins: PICO_LEFT_PINS,
  rightPins: PICO_RIGHT_PINS,
  bottomPins: PICO_DEBUG_PINS,
};

export function PicoBoard({ ledOn, gpio, input }: PicoBoardProps) {
  return <BoardRenderer ledOn={ledOn} config={PICO_CONFIG} gpio={gpio} input={input} />;
}
