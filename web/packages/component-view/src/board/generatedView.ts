import type { BoardView } from "./view.js";

export interface InventoryPin {
  name: string;
  gpio: number;
  port: string;
  aliases: string[];
  kind: "gpio";
}
export function outline(name: string, pins: InventoryPin[], count: number, buttons: string[]): BoardView {
  const rows = new Map<string, number>();
  const placed = pins.map((pin) => {
    const row = rows.get(pin.port) ?? 0;
    rows.set(pin.port, row + 1);
    const column = [...rows.keys()].indexOf(pin.port);
    return {
      name: pin.name,
      kind: pin.kind,
      gpio: pin.gpio,
      side: "left" as const,
      number: String(row + 1),
      at: { x: 4 + column * 19, y: 19 + row * 5 },
    };
  });
  return {
    version: 1,
    connectors: [],
    uarts: [],
    name,
    size: {
      width: Math.max(38, rows.size * 19, buttons.length * 12 + count * 5 + 4),
      height: 22 + Math.max(0, ...rows.values()) * 5,
    },
    pins: placed,
    background: { kind: "outline", color: "#176b50" },
    leds: Array.from({ length: count }, (_, index) => ({
      index,
      shape: "circle",
      color: "#ff4545",
      at: { x: 4 + index * 5, y: 10 },
    })),
    buttons: buttons.map((name, i) => ({
      name,
      at: { x: 4 + count * 5 + i * 12, y: 7 },
      size: { width: 10, height: 6 },
    })),
  };
}
