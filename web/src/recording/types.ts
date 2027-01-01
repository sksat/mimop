export type RecordedAction =
  | { kind: "spi"; transfer: { bus: number; words: number[]; hz: number } }
  | { kind: "i2c"; transfer: { bus: number; address: number; write?: number[]; read?: number; restart?: boolean; hz: number } }
  | { kind: "gpio"; pin: number; level: "high" | "low" | "release" }
  | { kind: "usb_peer"; spec: string; bytes: number[] }
  | { kind: "usb_cable"; plugged: boolean }
  | { kind: "usb_serial"; bytes: number[] }
  | { kind: "usb_dtr"; high: boolean }
  | { kind: "ethernet"; plugged: boolean }
  | { kind: "adc"; channel: number; millivolts: number }
  | { kind: "button"; name: string; pressed: boolean }
  | { kind: "reset" }
  | { kind: "uart"; port: number; bytes: number[] };
export interface RecordedInput { tick: number; action: RecordedAction }
export interface InputCapabilities { usb?: boolean; gpioDriveUpper?: number[]; gpioDriveLo: number; gpioDriveHi: number; buttons: string[]; adcChannels: number; uartPorts: number; ethernet: boolean; reset: boolean; pinFunctions?: string[][] }

export const EMPTY_INPUT_CAPABILITIES: InputCapabilities = { gpioDriveLo: 0, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: false };

export function parseInputCapabilities(json: string): InputCapabilities {
  try {
    const value: unknown = JSON.parse(json);
    if (!value || typeof value !== "object") return { ...EMPTY_INPUT_CAPABILITIES, buttons: [] };
    const v = value as Record<string, unknown>;
    const word = (x: unknown) => typeof x === "number" && Number.isInteger(x) && x >= 0 && x <= 0xffffffff ? x : 0;
    return {
      ...(Array.isArray(v.gpioDriveUpper) && {gpioDriveUpper:v.gpioDriveUpper.slice(0,2).map(word)}),
      gpioDriveLo: word(v.gpioDriveLo), gpioDriveHi: word(v.gpioDriveHi),
      buttons: Array.isArray(v.buttons) ? v.buttons.filter((x): x is string => typeof x === "string") : [],
      adcChannels: word(v.adcChannels), uartPorts: word(v.uartPorts), ...(v.usb === true && { usb: true }), ethernet: v.ethernet === true, reset: v.reset === true,
      ...(Array.isArray(v.pinFunctions) && v.pinFunctions.length && { pinFunctions: v.pinFunctions as string[][] }),
    };
  } catch { return { ...EMPTY_INPUT_CAPABILITIES, buttons: [] }; }
}

export function canDriveGpio(caps: InputCapabilities, pin: number): boolean {
  return Number.isInteger(pin) && pin >= 0 && pin < 128 &&
    (((pin < 32 ? caps.gpioDriveLo : pin<64 ? caps.gpioDriveHi : caps.gpioDriveUpper?.[(pin>>5)-2] ?? 0) >>> (pin % 32)) & 1) !== 0;
}
