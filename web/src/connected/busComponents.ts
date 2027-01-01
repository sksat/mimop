import { isControl, MAX_BUS_COMPONENTS } from "./specs";
import { isKnownBoard } from "../boards";
import { nativeBoard } from "../nativeBoard";
import { pendingPad } from "@sksat/mimop-component-view/data";
export { headerSignal } from "@sksat/mimop-component-view/data";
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

export function componentPins(specs: string[], componentStatus: BusComponentInfo[], board?: Board) {
  const pins = new Map<string, ComponentSignal>();
  let bus = 0;
  specs.forEach(spec => {
    const live = isControl(spec) ? undefined : componentStatus[bus++];
    for (const field of (live?.spec ?? spec).split(",").slice(1)) {
      const [signal, token] = field.toUpperCase().split("=").map(part => part.trim());
      if (token && /^(SCL|SDA|SCK|MOSI|MISO|CS|BL|DC|RST|UP|DOWN|LEFT|RIGHT|PRESS|PIN)$/.test(signal)) {
        const pin = live || !board ? token : isKnownBoard(board) ? pendingPad(board, token)
          : nativeBoard(board)?.inventory.pins.find(p => p.aliases.includes(token))?.name ?? token;
        pins.set(pin, { pin, signal, linked: live?.routed ?? isControl(spec), reason: null, ...(isControl(spec) && { control: true }) });
      }
    }
    for (const status of live?.signals ?? []) pins.set(status.pin, status);
  });
  return pins;
}

/** The supply that the other side of a button, a joystick or an LED connects to. */
export function returnRail(spec: string, board: Board) {
  const fields = spec.split(",");
  const toSupply = fields[0] === "led" ? fields.includes("active=low") : fields.includes("active=high");
  if (!toSupply) return "GND";
  return (nativeBoard(board)?.inventory.profile ?? board) === "arduino-uno" ? "5V" : "3V3";
}

/** Pin order printed on common modules. */
const PIN_ORDER = ["SCL", "SCK", "SDA", "MOSI", "MISO", "RST", "DC", "CS", "BL"];

/** The pins of one component, under the names that the board drawing uses. */
export function modulePins(spec: string, live?: BusComponentInfo, board?: Board) {
  const bySignal = new Map(Array.from(componentPins([spec], live ? [live] : [], board).values(), pin => [pin.signal.toUpperCase(), pin]));
  return Array.from(bySignal.values()).sort((a, b) => PIN_ORDER.indexOf(a.signal.toUpperCase()) - PIN_ORDER.indexOf(b.signal.toUpperCase()));
}
