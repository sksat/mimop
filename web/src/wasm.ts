import init, { EmulatorBridge } from "essiun-wasm";
import wasmUrl from "essiun-wasm/essiun_wasm_bg.wasm?url";

export type Board =
  | "pico"
  | "pico2"
  | "xiao-rp2040"
  | "xiao-rp2350"
  | "arduino-uno"
  | "nucleo-f411re"
  | "nucleo-l476rg"
  | "nucleo-f446re"
  | "nucleo-g071rb"
  | "nucleo-h743zi2"
  | "nucleo-h753zi"
  | "blue-pill";

let initialized = false;

export async function initWasm(): Promise<void> {
  if (!initialized) {
    await init({ module_or_path: wasmUrl });
    initialized = true;
  }
}

export function createEmulator(board: Board = "pico"): EmulatorBridge {
  return new EmulatorBridge(board);
}

export { EmulatorBridge };
