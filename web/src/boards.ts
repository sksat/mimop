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
  // anchors the RTT capability regression there) but its board profile
  // is still skeletal — no GPIO/LED routing, no ELF load. Hidden from
  // the user-facing picker until the XIAO RP2350 wiring lands.
  { id: "arduino-uno", displayName: "Arduino UNO" },
];

export function getBoardInfo(id: Board): BoardInfo {
  return BOARDS.find((b) => b.id === id)!;
}

const STORAGE_KEY = "essiun:board";

export function loadSavedBoard(): Board {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    // Note: `xiao-rp2350` is intentionally omitted from this allowlist —
    // see BOARDS above. Restoring a hidden id would make getBoardInfo()
    // return undefined and crash the next render.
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
