import type { InventoryPin } from "@sksat/mimop-component-view";
import type { Board } from "./wasm";

export interface Inventory {
  pins: InventoryPin[];
  ports: number[];
  leds: number;
  profile: Board;
}
let active: {id:Board; inventory:Inventory; buttons:string[]} | undefined;
export function setNativeBoard(id:Board, inventory:Inventory|undefined, buttons:string[]) {
  active = inventory ? {id,inventory,buttons} : undefined;
}
export function nativeBoard(id:string) {
  return active?.id === id ? active : undefined;
}
