import type { Board } from "./wasm";

export interface BoardInfo {
  id: Board;
  displayName: string;
}

export const BOARDS: BoardInfo[] = [
  { id: "pico", displayName: "Raspberry Pi Pico" },
  { id: "pico2", displayName: "Raspberry Pi Pico 2" },
  { id: "xiao-rp2040", displayName: "Seeeduino XIAO RP2040" },
  // `xiao-rp2350` is callable through the WASM bridge (UI-4 follow-up
  // anchors the RTT capability regression there) and UI-6 wired up its
  // GPIO snapshot, but the board profile still cannot *run* anything:
  // `XiaoRp2350System::load_elf` returns
  // "RP2350 ELF loading not yet implemented" and `step_one` / `run_until`
  // are no-ops, so a user who picked it would get a static picture and a
  // load error. It stays out of the picker until those delegate to
  // `Rp2350System` the way `Pico2System` already does.
  { id: "arduino-uno", displayName: "Arduino UNO" },
];

export function getBoardInfo(id: Board): BoardInfo {
  return BOARDS.find((b) => b.id === id)!;
}

const STORAGE_KEY = "essiun:board";

/** First entry of BOARDS is the default / fallback board. */
const DEFAULT_BOARD: Board = BOARDS[0].id;

function isKnownBoard(value: string | null): value is Board {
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

export function saveBoard(board: Board): void {
  try {
    localStorage.setItem(STORAGE_KEY, board);
  } catch {
    // localStorage unavailable
  }
}
