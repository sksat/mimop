import { pinLabel as builtInLabel } from "@sksat/mimop-component-view/data";
import type { BoardView } from "@sksat/mimop-component-view";
import type { InventoryPin } from "@sksat/mimop-component-view";
import type { Board } from "./wasm";

export interface Inventory {
  pins: InventoryPin[];
  ports: number[];
  leds: number;
  profile: Board;
}
let registered = new Set<string>();
let received=false;
const waiting=new Set<()=>void>();
export function nativeReady() {
  return received ? Promise.resolve() : new Promise<void>(resolve=>waiting.add(resolve));
}
export function registeredBoard(id:string|null):id is Board {
  return !!id && (registered.has(id)||active?.id===id);
}
let active: {id:Board; inventory:Inventory; buttons:string[]; view?:BoardView} | undefined;
export function setNativeBoard(id:Board, inventory:Inventory|undefined, buttons:string[],view?:BoardView,ids:string[]=[]) {
  registered=new Set(ids);
  received=true;
  for(const resolve of waiting) resolve();
  waiting.clear();
  active = inventory ? {id,inventory,buttons,view} : undefined;
}
export function nativeBoard(id:string) {
  return active?.id === id ? active : undefined;
}
export function pinLabel(board:Board,pin:number) {
  const native=nativeBoard(board);
  return native ? native.inventory.pins.find(p=>p.gpio===pin)?.name : builtInLabel(board,pin);
}
