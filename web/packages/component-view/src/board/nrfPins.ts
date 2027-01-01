export { XIAO_NRF52840_PINS as xiaoPins, headers } from "./generatedPins.ts";

export function nrfPad(pin: number) {
  return `P${pin >>> 5}.${String(pin % 32).padStart(2, "0")}`;
}
