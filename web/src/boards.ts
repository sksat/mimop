import { NUCLEO64_PROFILES } from "./components/board/nucleo64";
import { MB1364 } from "./components/board/nucleo144";
import { BLUE_PILL } from "./components/board/bluePill";
import type { Board } from "./wasm";

export interface BoardInfo {
  id: Board;
  displayName: string;
}

export const BOARDS: BoardInfo[] = [
  { id: "pico", displayName: "Raspberry Pi Pico" },
  { id: "pico2", displayName: "Raspberry Pi Pico 2" },
  { id: "xiao-rp2040", displayName: "Seeeduino XIAO RP2040" },
  { id: "xiao-rp2350", displayName: "Seeeduino XIAO RP2350" },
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
];

export function getBoardInfo(id: Board): BoardInfo {
  return BOARDS.find((b) => b.id === id)!;
}

/**
 * WF-D: highest UART port index the frontend keeps state for, plus one.
 *
 * `useEmulatorWorker` holds one discrete `useState` per port rather than
 * a `Record<number, string>`, so the port count is baked into the hook.
 * `boards.test.ts` asserts every `BOARD_UART_PORTS` entry stays below
 * this bound, which is what stops an extra UART from being drained by the
 * worker and then dropped on the floor by a hook that has nowhere to put
 * it.
 */
export const MAX_UART_PORTS = 3;

/**
 * Buttons the board drawing renders itself, with the GPIO each is wired to
 * (Nucleo B1: PC13, UM1724, UM2324 and UM2407). RecordedInputs and the drive-pin list leave
 * these out so each button has a single control: a second, latched control
 * (a held panel button or a GPIO drive on the same pin) would keep the pin
 * asserted after the drawing's button is released.
 */
export const BOARD_ART_BUTTONS: Partial<Record<Board, Readonly<Record<string, number>>>> = Object.fromEntries(
  Object.entries({ ...NUCLEO64_PROFILES, ...MB1364 }).map(([board, profile]) => [board, { B1: profile.buttonGpio }]),
);
BOARD_ART_BUTTONS["xiao-ch32x035"] = { R: 28, B: 49 };
BOARD_ART_BUTTONS["nrf52840-dk"] = { B1: 11, B2: 12, B3: 24, B4: 25 };

/**
 * WF-D: the UART ports the workbench surfaces for each board.
 *
 * Keyed on the *SoC's* UART count, deliberately not on what the
 * breakout's silkscreen labels. `xiao-rp2040` is `[0, 1]` even though
 * Seeed's silkscreen exposes a single UART pair: the RP2040 die has both
 * PL011 blocks and firmware is free to route UART1 to any GPIO through
 * the function-select mux. Statically hiding port 1 would mean the
 * worker never drains it — the bytes vanish from the UI with no error,
 * and the 32-byte TX FIFO wedges once it fills.
 *
 * The F411RE, F446RE, L476RG and G071RB expose only USART2 on the ST-LINK
 * VCP (PA2/PA3) as UART0. G071RB's LPUART1 header pins do not
 * provide a second console.
 *
 * `arduino-uno` is `[0]` because the ATmega328P genuinely has one USART;
 * `BoardSystem::drain_uart_tx` returns empty for every other index
 * there, so listing more ports would only render dead panes.
 */
export const BOARD_UART_PORTS: Record<Board, readonly number[]> = {
  pico: [0, 1],
  pico2: [0, 1],
  "xiao-rp2040": [0, 1],
  "xiao-rp2350": [0, 1],
  "xiao-ch32x035": [0],
  "nrf52840-dk": [], "xiao-nrf52840": [],
  "arduino-uno": [0],
  "nucleo-f411re": [0],
  "nucleo-l476rg": [0],
  "nucleo-f446re": [0],
  "nucleo-g071rb": [0],
  "nucleo-h743zi2": [MB1364["nucleo-h743zi2"].vcp.uart],
  "nucleo-h753zi": [MB1364["nucleo-h753zi"].vcp.uart],
  "blue-pill": [0, 1, 2],
};

/**
 * WF-D: `BOARD_UART_PORTS` lookup for callers that hold an unvalidated
 * board id — the worker receives `board` as a bare string over
 * `postMessage`, with no `Board` narrowing on the wire.
 *
 * Falls back to `[0]`: every supported SoC has at least UART0. An id
 * outside the table means `createEmulator` already threw during `init`,
 * so the emulator is null and the fallback list is never actually
 * drained; it exists so the drain loop cannot be handed `undefined`.
 *
 * `Object.hasOwn` rather than a plain lookup with `??`: the table is an
 * object literal, so `uartPortsForBoard("constructor")` would otherwise
 * return `Object.prototype.constructor` — truthy, so the `??` never
 * fires — and hand the drain loop a `Function` to iterate.
 */
export function uartPortsForBoard(board: string): readonly number[] {
  return Object.hasOwn(BOARD_UART_PORTS, board)
    ? (BOARD_UART_PORTS as Record<string, readonly number[]>)[board]
    : [0];
}

const STORAGE_KEY = "mimop:board";
const URL_PARAM = "board";

/** First entry of BOARDS is the default / fallback board. */
const DEFAULT_BOARD: Board = BOARDS[0].id;

export function isKnownBoard(value: string | null): value is Board {
  return BOARDS.some((b) => b.id === value);
}

export function loadSavedBoard(): Board {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    // Validate against BOARDS rather than a hand-written string chain:
    // restoring an id the picker does not list (a board hidden mid-
    // development, or a stale id from an older build) would make
    // getBoardInfo() return undefined and crash the next render.
    if (isKnownBoard(saved)) return saved;
  } catch {
    // localStorage unavailable (e.g. Safari private mode)
  }
  return DEFAULT_BOARD;
}

/** The board named in the URL wins over the last one used here, so that a copied address opens the same board. */
export function initialBoard(): Board {
  const linked = new URLSearchParams(location.search).get(URL_PARAM);
  return isKnownBoard(linked) ? linked : loadSavedBoard();
}

export function showBoardInUrl(board: Board, project?: string): void {
  const url = new URL(location.href);
  if (project) {
    url.searchParams.delete(URL_PARAM);
    url.searchParams.set("project", project);
  } else {
    url.searchParams.delete("project");
    url.searchParams.set(URL_PARAM, board);
  }
  if (url.href === location.href) return;
  history.replaceState(history.state, "", url);
}

export function urlWithoutBoard(href: string): string {
  const url = new URL(href);
  url.searchParams.delete(URL_PARAM);
  url.searchParams.delete("project");
  return url.href;
}

export function saveBoard(board: Board): void {
  try {
    localStorage.setItem(STORAGE_KEY, board);
  } catch {
    // localStorage unavailable
  }
}
