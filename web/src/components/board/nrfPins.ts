import type { PinDef } from "./BoardParts";
import { XIAO_2040_PINS } from "./pinTables";

export function nrfPad(pin: number) {
  return `P${pin >>> 5}.${String(pin % 32).padStart(2, "0")}`;
}

export const xiaoPins = {
  leftPins: XIAO_2040_PINS.leftPins.map((p, i) => ({
    ...p, gpio: [2, 3, 28, 29, 4, 5, 43][i],
    label: i === 4 || i === 5 ? `D${i}/A${i}/${i === 4 ? "SDA" : "SCL"}` : p.label,
  })),
  rightPins: XIAO_2040_PINS.rightPins.map((p, i) => i < 3 ? p : { ...p, gpio: 50 - i }),
};

type Contact = PinDef & { arduino?: string };
function header(name: string, x: number, y: number, pads: (number | string)[], aliases: string[] = []) {
  const pins = pads.map((pad, i): Contact => {
    const pin = i + 1;
    if (typeof pad === "number") return { pin, gpio: pad, label: nrfPad(pad), arduino: aliases[i], color: "gpio" };
    return { pin, label: pad, color: pad === "GND" ? "gnd" : pad === "RESET" ? "sys" : pad === "NC" ? "nc" : "pwr" };
  });
  return { name, x, y, pins };
}

// nRF52840 DK hardware description, Fig. 20. P24 runs right to left, odd pins above even.
export const headers = [
  header("P1", 36, 132, ["VDD", "VDD", "RESET", "VDD", "5V", "GND", "GND", "NC"]),
  header("P2", 36, 240, [3, 4, 28, 29, 30, 31], ["A0", "A1", "A2", "A3", "A4", "A5"]),
  header("P4", 264, 89, [27, 26, 2, "GND", 47, 46, 45, 44, 43, 42],
    ["D15", "D14", "AREF", "", "D13", "D12", "D11", "D10", "D9", "D8"]),
  header("P3", 264, 215, [40, 39, 38, 37, 36, 35, 34, 33], ["D7", "D6", "D5", "D4", "D3", "D2", "D1", "D0"]),
  header("P6", 264, 323, [10, 9, 8, 7, 6, 5, 1, 0]),
  header("P24", 252, 443, [11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 32, 41, "GND"]),
];
