import { BLUE_PILL } from "../components/board/bluePill.ts";
import { nucleo64Profile } from "../components/board/nucleo64.ts";
import { connectors } from "../components/board/nucleo144.ts";
import type { Board } from "../wasm";

export interface BusDeviceInfo {
  index: number;
  spec: string;
  instance: string;
  routed: boolean;
  everRouted: boolean;
  signals?: DeviceSignal[];
  selected: boolean | null;
}

export const isControl = (spec: string) => /^(button|joystick),/.test(spec);
export const MAX_CONTROLS = 8;
export const MAX_DEVICES = 8;
export const MAX_SPEC_LENGTH = 128;

export function parseBusDevices(json: string): BusDeviceInfo[] {
  const value: unknown = JSON.parse(json);
  if (!Array.isArray(value) || value.length > MAX_DEVICES) throw new Error("Invalid bus device list.");
  return value.map((item: unknown, index) => {
    if (!item || typeof item !== "object") throw new Error("Invalid bus device.");
    const { index: id, spec, instance, routed, everRouted, selected, signals } = item as Record<string, unknown>;
    if (id !== index || typeof spec !== "string" || !spec || typeof instance !== "string" || !instance ||
        typeof routed !== "boolean" || typeof everRouted !== "boolean" || (selected !== null && typeof selected !== "boolean")) {
      throw new Error("Invalid bus device.");
    }
    const device = { index, spec, instance, routed, everRouted, selected };
    if (signals === undefined) return device;
    if (!Array.isArray(signals) || !signals.every(isSignal)) throw new Error("Invalid device signals.");
    return { ...device, signals };
  });
}

export function addDevice(specs: string[], input: string): string[] {
  const spec = input.trim();
  if (deviceLimitError(specs, spec)) return specs;
  const key = comparisonKey(spec);
  return specs.some(old => comparisonKey(old) === key) ? specs : [...specs, spec];
}

export function removeDevice(specs: string[], index: number): string[] {
  return specs.filter((_, i) => i !== index);
}

export function deviceExamples(board: Board): string[] {
  switch (board) {
    case "pico":
    case "pico2":
    case "xiao-rp2040":
    case "xiao-rp2350":
      return [
        "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21",
        "w25q16,sck=GP2,mosi=GP3,miso=GP4,cs=GP1",
        "24c02@0x50,scl=GP7,sda=GP6",
        "joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A",
        "button,pin=GP7,name=B",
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

export function deviceFlags(specs: string[]): string {
  return specs.map(spec => ` --device '${spec.replaceAll("'", "'\\''")}'`).join("");
}

interface DeviceSignal {
  signal: string;
  pin: string;
  linked: boolean;
  reason: string | null;
}

function isSignal(value: unknown): value is DeviceSignal {
  if (!value || typeof value !== "object") return false;
  const { signal, pin, linked, reason } = value as Record<string, unknown>;
  return typeof signal === "string" && !!signal && typeof pin === "string" && !!pin &&
    typeof linked === "boolean" && (reason === null || typeof reason === "string");
}

export function validDeviceSpecs(value: unknown): value is string[] {
  return Array.isArray(value) && value.length <= MAX_DEVICES + MAX_CONTROLS && value.every(spec =>
    typeof spec === "string" && !!spec.trim() && spec.length <= MAX_SPEC_LENGTH && !/[\r\n]/.test(spec)) && value.filter(isControl).length <= MAX_CONTROLS && value.filter(s => !isControl(s)).length <= MAX_DEVICES;
}

export function deviceLimitError(specs: string[], spec: string) {
  if (isControl(spec) && specs.filter(isControl).length >= MAX_CONTROLS) return "Maximum of 8 controls.";
  if (!isControl(spec) && specs.filter(s => !isControl(s)).length >= MAX_DEVICES) return `Maximum of ${MAX_DEVICES} devices.`;
  if (!validDeviceSpecs([spec])) return `Enter one line of up to ${MAX_SPEC_LENGTH} characters.`;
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

function gpioPad(gpio: number) {
  return `P${String.fromCharCode(65 + (gpio >>> 4))}${gpio & 15}`;
}

function pendingPad(board: Board, alias: string) {
  if (board === "nucleo-h743zi2" || board === "nucleo-h753zi") {
    return Object.values(connectors).flat().find(pin => pin.label === alias)?.pad ?? alias;
  }
  const pins = board === "blue-pill" ? BLUE_PILL.pins : nucleo64Profile(board)?.pins;
  if (!pins) return alias;
  const header = [...pins.leftPins, ...pins.rightPins];
  if (board === "blue-pill") header.push(...BLUE_PILL.pins.bottomPins ?? []);
  const gpio = header.find(pin => pin.label.split(/[ /]/)[0] === alias)?.gpio;
  return gpio === undefined ? alias : gpioPad(gpio);
}

export function devicePins(specs: string[], devices: BusDeviceInfo[], board?: Board) {
  const pins = new Map<string, DeviceSignal>();
  let bus = 0;
  specs.forEach(spec => {
    const live = isControl(spec) ? undefined : devices[bus++];
    for (const field of (live?.spec ?? spec).split(",").slice(1)) {
      const [signal, token] = field.toUpperCase().split("=").map(part => part.trim());
      if (token && /^(SCL|SDA|SCK|MOSI|MISO|CS|BL|DC|RST|UP|DOWN|LEFT|RIGHT|PRESS|PIN)$/.test(signal)) {
        const pin = !live && board ? pendingPad(board, token) : token;
        pins.set(pin, { pin, signal, linked: live?.routed ?? isControl(spec), reason: null });
      }
    }
    for (const status of live?.signals ?? []) pins.set(status.pin, status);
  });
  return pins;
}

/** Pin order printed on common modules. */
const PIN_ORDER = ["SCL", "SCK", "SDA", "MOSI", "MISO", "RST", "DC", "CS", "BL"];

/** The pins of one part, under the names that the board drawing uses. */
export function partPins(spec: string, live?: BusDeviceInfo, board?: Board) {
  const bySignal = new Map(Array.from(devicePins([spec], live ? [live] : [], board).values(), pin => [pin.signal.toUpperCase(), pin]));
  return Array.from(bySignal.values()).sort((a, b) => PIN_ORDER.indexOf(a.signal.toUpperCase()) - PIN_ORDER.indexOf(b.signal.toUpperCase()));
}

export function headerSignal(pins: ReturnType<typeof devicePins>, label: string, gpio?: number) {
  if (!pins.size) return undefined;
  const [alias, padName] = label.split(/[ /]/);
  // MB1364 also displays pads outside the PA–PD GPIO snapshot.
  const pad = gpio === undefined ? padName ?? alias : gpioPad(gpio);
  return pins.get(pad) ?? pins.get(alias) ?? pins.get(`GP${gpio}`);
}
