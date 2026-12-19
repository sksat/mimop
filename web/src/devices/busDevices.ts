import type { Board } from "../wasm";

export interface BusDeviceInfo {
  index: number;
  spec: string;
  instance: string;
  routed: boolean;
  selected: boolean | null;
}

export const MAX_DEVICES = 8;

export function parseBusDevices(json: string): BusDeviceInfo[] {
  const value: unknown = JSON.parse(json);
  if (!Array.isArray(value) || value.length > MAX_DEVICES) throw new Error("Invalid bus device list.");
  return value.map((item: unknown, index) => {
    if (!item || typeof item !== "object") throw new Error("Invalid bus device.");
    const { index: id, spec, instance, routed, selected } = item as Record<string, unknown>;
    if (id !== index || typeof spec !== "string" || !spec || typeof instance !== "string" || !instance ||
        typeof routed !== "boolean" || (selected !== null && typeof selected !== "boolean")) {
      throw new Error("Invalid bus device.");
    }
    return { index, spec, instance, routed, selected };
  });
}

export function addDevice(specs: string[], input: string): string[] {
  const spec = input.trim();
  return !spec || specs.includes(spec) ? specs : [...specs, spec];
}

export function removeDevice(specs: string[], index: number): string[] {
  return specs.filter((_, i) => i !== index);
}

export function deviceExamples(board: Board): string[] {
  switch (board) {
    case "nucleo-f411re":
    case "nucleo-f446re":
    case "nucleo-g071rb":
      return ["w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PB6", "24c02@0x50,scl=PB8,sda=PB9"];
    case "nucleo-h743zi2":
      return ["w25q16,sck=PA5,mosi=PB5,miso=PA6,cs=PB6,spi=1", "24c02@0x50,scl=PB8,sda=PB9,i2c=1"];
    case "blue-pill":
      return ["w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PA4", "24c02@0x50,scl=PB6,sda=PB7"];
    default:
      return [];
  }
}

export function deviceFlags(specs: string[]): string {
  return specs.map(spec => ` --device '${spec.replaceAll("'", "'\\''")}'`).join("");
}
