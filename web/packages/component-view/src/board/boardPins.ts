import { BLUE_PILL } from "./bluePill.ts";
import { headersFor } from "./nucleo144.ts";
import { padName } from "./nucleoHeaders.ts";
import { nucleo64Headers, nucleo64Profile } from "./nucleo64.ts";
import { headers, nrfPad, xiaoPins } from "./nrfPins.ts";
import { PICO_LEFT_PINS, PICO_RIGHT_PINS } from "./picoFamily.ts";
import { edgePins } from "./generatedPins.ts";
import { UNO_PINS, XIAO_2040_PINS, XIAO_2350_PINS, XIAO_CH32_PINS } from "./pinTables.ts";
import type { BoardId as Board } from "./catalog.js";

export interface HeaderPin {
  /** The name that a component spec uses. */
  name: string;
  gpio?: number;
  /** The other names on the board, such as D13. */
  aliases: string[];
}

function sources(board: Board): { pins: { label: string; gpio?: number }[]; name: (gpio: number, label: string) => string } {
  const sides = ({ leftPins, rightPins }: { leftPins: { label: string; gpio?: number }[]; rightPins: { label: string; gpio?: number }[] }) => [...leftPins, ...rightPins];
  const rp = (gpio: number) => `GP${gpio}`;
  const alias = (_: number, label: string) => label.split("/")[0];
  switch (board) {
    case "pico-w": case "pico": case "pico2": return { pins: [...PICO_LEFT_PINS, ...PICO_RIGHT_PINS], name: rp };
    case "xiao-rp2040": return { pins: sides(XIAO_2040_PINS), name: rp };
    case "xiao-rp2350": return { pins: sides(XIAO_2350_PINS), name: rp };
    case "xiao-ch32x035": return { pins: sides(XIAO_CH32_PINS), name: alias };
    case "arduino-uno": return { pins: sides(UNO_PINS), name: alias };
    case "xiao-nrf52840": return { pins: sides(xiaoPins), name: nrfPad };
    case "nrf52840-dk": return { pins: headers.flatMap(({ pins }) => pins), name: nrfPad };
    case "nrf52840-dongle": return { pins: sides(edgePins[board]), name: alias };
    case "blue-pill": return { pins: sides(BLUE_PILL.pins), name: padName };
    case "arduino-nano": return { pins: sides(edgePins[board]), name: alias };
    default: {
      const profile = nucleo64Profile(board);
      return { pins: profile ? Object.values(nucleo64Headers(profile)).flat() : [], name: padName };
    }
  }
}

/** The GPIO pins on the headers of a board, each once. */
export function headerPins(board: Board): HeaderPin[] {
  const pins = new Map<string, HeaderPin>();
  const add = (name: string, label: string, gpio?: number) => {
    const pin = pins.get(name) ?? { name, gpio, aliases: [] };
    for (const alias of label.split(/[ /]/)) {
      if (alias && alias !== name && !pin.aliases.includes(alias)) pin.aliases.push(alias);
    }
    pins.set(name, pin);
  };
  if (board === "nucleo-h743zi2" || board === "nucleo-h753zi") {
    for (const { label, pad, gpio } of Object.values(headersFor(board)).flat()) {
      if (pad && /^P[A-K]\d+$/.test(pad)) add(pad, label, gpio);
    }
  } else {
    const { pins: source, name } = sources(board);
    for (const { label, gpio } of source) if (gpio !== undefined) add(name(gpio, label), label, gpio);
  }
  return [...pins.values()];
}
