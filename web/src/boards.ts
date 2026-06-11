import type { Board } from "./wasm";

export interface BoardInfo {
  id: Board;
  displayName: string;
}

export const BOARDS: BoardInfo[] = [
  { id: "pico", displayName: "Raspberry Pi Pico" },
  { id: "pico2", displayName: "Raspberry Pi Pico 2" },
  { id: "xiao-rp2040", displayName: "Seeeduino XIAO RP2040" },
  { id: "arduino-uno", displayName: "Arduino UNO" },
];

export function getBoardInfo(id: Board): BoardInfo {
  return BOARDS.find((b) => b.id === id)!;
}

const STORAGE_KEY = "essiun:board";

export function loadSavedBoard(): Board {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (
      saved === "pico" ||
      saved === "pico2" ||
      saved === "xiao-rp2040" ||
      saved === "arduino-uno"
    )
      return saved;
  } catch {
    // localStorage unavailable (e.g. Safari private mode)
  }
  return "pico";
}

export function saveBoard(board: Board): void {
  try {
    localStorage.setItem(STORAGE_KEY, board);
  } catch {
    // localStorage unavailable
  }
}
