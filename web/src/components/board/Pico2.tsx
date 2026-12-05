import type { BoardInputProps } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import pico2BoardSvgRaw from "../../assets/board-rp-pico2.svg?raw";
import {
  PICO_DEBUG_PAD_LAYOUT,
  PICO_DEBUG_PINS,
  PICO_LEFT_PINS,
  PICO_PIN_LAYOUT,
  PICO_RIGHT_PINS,
  picoLedTransform,
} from "./picoFamily";

import type { GpioSnapshot } from "../../worker/protocol";

interface Pico2BoardProps {
  ledOn: boolean | undefined;
  /** UI-6: real-time GPIO output snapshot (optional; overlay disabled when undefined). */
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

/**
 * Raspberry Pi Pico 2 board art.
 *
 * UI-9: the Pico 2 used to borrow the Pico 1 component wholesale, which
 * made the two boards visually indistinguishable in the workbench. The
 * boards really are pin-compatible — same 40-pin header, same GP
 * numbering, same micro-USB jack, same GPIO25 LED, same bottom-edge SWD
 * pads — so the pin tables are shared verbatim via `picoFamily` and the
 * differentiation lives entirely in the SVG silkscreen
 * (`board-rp-pico2.svg`: "Raspberry Pi Pico 2" board name + "RP2350"
 * chip marking).
 *
 * Note the RP2350 exposes 48 GPIOs but the Pico 2 header still only
 * breaks out GP0-GP28, so no extra pin rows are needed — the renderer
 * simply never looks up the hi bank for this board.
 */
const PICO2_CONFIG: BoardConfig = {
  svgRaw: pico2BoardSvgRaw,
  artId: "rp-pico2",
  resetLabel: "RUN (reset)",
  ledLabel: "GPIO25 LED",
  ledSvgTransform: picoLedTransform,
  pinLayout: { ...PICO_PIN_LAYOUT, bottom: PICO_DEBUG_PAD_LAYOUT },
  leftPins: PICO_LEFT_PINS,
  rightPins: PICO_RIGHT_PINS,
  bottomPins: PICO_DEBUG_PINS,
};

export function Pico2Board({ ledOn, gpio, input }: Pico2BoardProps) {
  return <BoardRenderer ledOn={ledOn} config={PICO2_CONFIG} gpio={gpio} input={input} />;
}
