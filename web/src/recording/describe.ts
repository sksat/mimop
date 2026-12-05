import type { Board } from "../wasm";
import type { RecordedAction } from "./types";
import { pinLabel } from "../components/board/pinLabel";

export function describeAction(action: RecordedAction, board: Board): string {
  switch (action.kind) {
    case "gpio":
      return `${pinLabel(board, action.pin) ?? `GPIO${action.pin}`} ${action.level}`;
    case "adc":
      return `ADC${action.channel} ${(action.millivolts / 1000).toFixed(3)} V`;
    case "reset":
      return "RESET";
    case "button":
      return `button ${action.name} ${action.pressed ? "pressed" : "released"}`;
    case "uart":
      return `UART${action.port} ${JSON.stringify(String.fromCharCode(...action.bytes))}`;
  }
}
