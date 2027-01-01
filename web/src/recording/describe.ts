import type { Board } from "../wasm";
import type { RecordedAction } from "./types";
import { pinLabel } from "../nativeBoard";
import { adcChannelLabel, formatMillivolts } from "../components/board/adcInput";

export function describeAction(action: RecordedAction, board: Board): string {
  switch (action.kind) {
    case "gpio":
      return `${pinLabel(board, action.pin) ?? `GPIO${action.pin}`} ${action.level}`;
    case "spi":
      return `SPI${action.transfer.bus} (${action.transfer.words.length} words)`;
    case "i2c":
      return `I2C${action.transfer.bus} at 0x${action.transfer.address.toString(16)}`;
    case "adc":
      return `${adcChannelLabel(board, action.channel)} ${formatMillivolts(action.millivolts)}`;
    case "usb_peer": return `USB peer ${action.spec}`;
    case "usb_cable":
      return `USB cable ${action.plugged ? "plugged in" : "unplugged"}`;
    case "usb_serial":
      return `USB ${JSON.stringify(String.fromCharCode(...action.bytes))}`;
    case "usb_dtr":
      return action.high ? "USB DTR on" : "USB DTR off";
    case "ethernet":
      return `Ethernet cable ${action.plugged ? "plugged in" : "unplugged"}`;
    case "reset":
      return "RESET";
    case "button":
      return `button ${action.name} ${action.pressed ? "pressed" : "released"}`;
    case "uart":
      return `UART${action.port} ${JSON.stringify(String.fromCharCode(...action.bytes))}`;
  }
}
