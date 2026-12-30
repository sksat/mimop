import { boards, BOARD_ART_BUTTONS } from "@sksat/mimop-component-view/data";
export { BOARD_ART_BUTTONS };
import type { Board } from "./wasm";

export interface BoardInfo {
  id: Board;
  displayName: string;
}

export const BOARDS: BoardInfo[] = boards.filter(board => board.id !== "pico-w");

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
 * `Board::drain_uart_tx` returns empty for every other index
 * there, so listing more ports would only render dead panes.
 */
export const BOARD_UART_PORTS: Record<Board, readonly number[]> = {
  pico: [0, 1],
  pico2: [0, 1],
  "xiao-rp2040": [0, 1],
  "xiao-rp2350": [0, 1],
  "xiao-ch32x035": [0],
  "nrf52840-dk": [0, 1], "xiao-nrf52840": [0, 1],
  "arduino-uno": [0],
  "nucleo-f411re": [0],
  "nucleo-l476rg": [0],
  "nucleo-f446re": [0],
  "nucleo-g071rb": [0],
  "nucleo-h743zi2": [0],
  "nucleo-h753zi": [0],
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
