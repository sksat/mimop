import { isControl, MAX_BUS_COMPONENTS } from "./specs";
import { BLUE_PILL } from "../components/board/bluePill.ts";
import { nucleo64Profile } from "../components/board/nucleo64.ts";
import { connectors } from "../components/board/nucleo144.ts";
import type { Board } from "../wasm";

export interface BusComponentInfo {
  index: number;
  spec: string;
  instance: string;
  routed: boolean;
  everRouted: boolean;
  signals?: ComponentSignal[];
  selected: boolean | null;
}

export function parseBusComponents(json: string): BusComponentInfo[] {
  const value: unknown = JSON.parse(json);
  if (!Array.isArray(value) || value.length > MAX_BUS_COMPONENTS) throw new Error("Invalid bus status list.");
  return value.map((item: unknown, index) => {
    if (!item || typeof item !== "object") throw new Error("Invalid bus status.");
    const { index: id, spec, instance, routed, everRouted, selected, signals } = item as Record<string, unknown>;
    if (id !== index || typeof spec !== "string" || !spec || typeof instance !== "string" || !instance ||
        typeof routed !== "boolean" || typeof everRouted !== "boolean" || (selected !== null && typeof selected !== "boolean")) {
      throw new Error("Invalid bus status.");
    }
    const component = { index, spec, instance, routed, everRouted, selected };
    if (signals === undefined) return component;
    if (!Array.isArray(signals) || !signals.every(isSignal)) throw new Error("Invalid bus signals.");
    return { ...component, signals };
  });
}

interface ComponentSignal {
  signal: string;
  pin: string;
  linked: boolean;
  reason: string | null;
}

function isSignal(value: unknown): value is ComponentSignal {
  if (!value || typeof value !== "object") return false;
  const { signal, pin, linked, reason } = value as Record<string, unknown>;
  return typeof signal === "string" && !!signal && typeof pin === "string" && !!pin &&
    typeof linked === "boolean" && (reason === null || typeof reason === "string");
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

export function componentPins(specs: string[], componentStatus: BusComponentInfo[], board?: Board) {
  const pins = new Map<string, ComponentSignal>();
  let bus = 0;
  specs.forEach(spec => {
    const live = isControl(spec) ? undefined : componentStatus[bus++];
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

/** The pins of one component, under the names that the board drawing uses. */
export function modulePins(spec: string, live?: BusComponentInfo, board?: Board) {
  const bySignal = new Map(Array.from(componentPins([spec], live ? [live] : [], board).values(), pin => [pin.signal.toUpperCase(), pin]));
  return Array.from(bySignal.values()).sort((a, b) => PIN_ORDER.indexOf(a.signal.toUpperCase()) - PIN_ORDER.indexOf(b.signal.toUpperCase()));
}

export function headerSignal(pins: ReturnType<typeof componentPins>, label: string, gpio?: number) {
  if (!pins.size) return undefined;
  const [alias, padName] = label.split(/[ /]/);
  // MB1364 also displays pads outside the PA–PD GPIO snapshot.
  const pad = gpio === undefined ? padName ?? alias : gpioPad(gpio);
  return pins.get(pad) ?? pins.get(alias) ?? pins.get(`GP${gpio}`);
}
