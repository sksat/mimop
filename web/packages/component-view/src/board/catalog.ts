import { NUCLEO64_PROFILES } from "./nucleo64";
import { MB1364 } from "./nucleo144";
import { BLUE_PILL } from "./bluePill";

export const boards = [
  { id: "pico", displayName: "Raspberry Pi Pico" },
  { id: "pico2", displayName: "Raspberry Pi Pico 2" },
  { id: "xiao-rp2040", displayName: "Seeed Studio XIAO RP2040" },
  { id: "xiao-rp2350", displayName: "Seeed Studio XIAO RP2350" },
  { id: "xiao-ch32x035", displayName: "Seeed Studio XIAO CH32X035" },
  { id: "nrf52840-dk", displayName: "Nordic nRF52840 DK" },
  { id: "xiao-nrf52840", displayName: "Seeed Studio XIAO nRF52840" },
  { id: "arduino-uno", displayName: "Arduino UNO" },
  { id: "nucleo-f411re", displayName: NUCLEO64_PROFILES["nucleo-f411re"].boardName },
  { id: "nucleo-l476rg", displayName: NUCLEO64_PROFILES["nucleo-l476rg"].boardName },
  { id: "nucleo-f446re", displayName: NUCLEO64_PROFILES["nucleo-f446re"].boardName },
  { id: "nucleo-g071rb", displayName: NUCLEO64_PROFILES["nucleo-g071rb"].boardName },
  { id: "nucleo-h743zi2", displayName: MB1364["nucleo-h743zi2"].boardName },
  { id: "nucleo-h753zi", displayName: MB1364["nucleo-h753zi"].boardName },
  { id: "blue-pill", displayName: BLUE_PILL.boardName },
  { id: "pico-w", displayName: "Raspberry Pi Pico W" },
] as const;

export type BoardId = typeof boards[number]["id"];

export const BOARD_ART_BUTTONS: Partial<Record<BoardId, Readonly<Record<string, number>>>> = Object.fromEntries(
  Object.entries({ ...NUCLEO64_PROFILES, ...MB1364 }).map(([board, profile]) => [board, { B1: profile.buttonGpio }]),
);
BOARD_ART_BUTTONS["xiao-ch32x035"] = { R: 28, B: 49 };
BOARD_ART_BUTTONS["nrf52840-dk"] = { B1: 11, B2: 12, B3: 24, B4: 25 };
