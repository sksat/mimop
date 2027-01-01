import { nativeBoard } from "../nativeBoard";
import type { Board } from "../wasm";

export const isControl = (spec: string) => /^(led|button|joystick),/.test(spec);
export const MAX_CONTROLS = 8;
export const MAX_BUS_COMPONENTS = 8;
export const MAX_SPEC_LENGTH = 128;

export function addComponent(specs: string[], input: string): string[] {
  const spec = input.trim();
  if (componentLimitError(specs, spec)) return specs;
  const key = comparisonKey(spec);
  return specs.some(old => comparisonKey(old) === key) ? specs : [...specs, spec];
}

export function removeComponent(specs: string[], index: number): string[] {
  return specs.filter((_, i) => i !== index);
}

export function componentExamples(board: Board): string[] {
  switch (nativeBoard(board)?.inventory.profile ?? board) {
    case "arduino-uno":
      return ["24c02@0x50,scl=PC5,sda=PC4", "i2c-regs@0x08,scl=PC5,sda=PC4"];
    case "pico":
    case "pico2":
    case "xiao-rp2040":
    case "xiao-rp2350":
      return [
        "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21",
        "w25q16,sck=GP2,mosi=GP3,miso=GP4,cs=GP5",
        "24c02@0x50,scl=GP7,sda=GP6",
        "joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A",
        "button,pin=GP7,name=B",
        "led,pin=GP2,name=D",
      ];
    case "nucleo-f411re":
    case "nucleo-l476rg":
    case "nucleo-f446re":
    case "nucleo-g071rb":
      return ["w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PB6", "24c02@0x50,scl=PB8,sda=PB9"];
    case "nucleo-h743zi2":
    case "nucleo-h753zi":
      return ["w25q16,sck=PA5,mosi=PB5,miso=PA6,cs=PB6,spi=1", "24c02@0x50,scl=PB8,sda=PB9,i2c=1"];
    case "blue-pill":
      return ["w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PA4", "24c02@0x50,scl=PB6,sda=PB7"];
    default:
      return [];
  }
}

export function componentFlags(specs: string[]): string {
  return specs.map(spec => ` --component '${spec.replaceAll("'", "'\\''")}'`).join("");
}

export function validComponentSpecs(value: unknown): value is string[] {
  return Array.isArray(value) && value.length <= MAX_BUS_COMPONENTS + MAX_CONTROLS && value.every(spec =>
    typeof spec === "string" && !!spec.trim() && spec.length <= MAX_SPEC_LENGTH && !/[\r\n]/.test(spec)) && value.filter(isControl).length <= MAX_CONTROLS && value.filter(s => !isControl(s)).length <= MAX_BUS_COMPONENTS;
}

export function componentLimitError(specs: string[], spec: string) {
  if (isControl(spec) && specs.filter(isControl).length >= MAX_CONTROLS) return "Maximum of 8 controls.";
  if (!isControl(spec) && specs.filter(s => !isControl(s)).length >= MAX_BUS_COMPONENTS) return `Maximum of ${MAX_BUS_COMPONENTS} bus components.`;
  if (!validComponentSpecs([spec])) return `Enter one line of up to ${MAX_SPEC_LENGTH} characters.`;
}

// Preserve the original spec for the bridge, which resolves board-specific aliases.
function comparisonKey(spec: string) {
  const [head, ...fields] = spec.toLowerCase().split(",").map(part => part.trim());
  const [model, address] = head.split("@");
  const addr = address ?? (model.startsWith("24c") ? "0x50" : undefined);
  const normalized = addr && /^(0x[0-9a-f]+|[0-9]+)$/.test(addr)
    ? "@0x" + Number(addr).toString(16).padStart(2, "0") : addr ? "@" + addr : "";
  return [model + normalized, ...fields.map(field => field.replace(/^(spi|i2c)=0+([1-8])$/, "$1=$2")).sort()].join(",");
}
