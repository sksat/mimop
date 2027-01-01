import { pinLabel as builtInLabel } from "@sksat/mimop-component-view/data";
import type { BoardView, InventoryPin } from "@sksat/mimop-component-view";
import type { Board } from "./wasm";

export interface Inventory {
  pins: InventoryPin[];
  ports: number[];
  leds: number;
  profile: Board;
}

type SelectBoard = (board: Board) => Promise<void>;
let session: { id: Board; select?: SelectBoard; registered: Set<string> } | undefined;
let active: { id: Board; inventory: Inventory; view?: BoardView } | undefined;
const waiting = new Set<() => void>();

export function nativeReady() {
  return session ? Promise.resolve() : new Promise<void>(resolve => waiting.add(resolve));
}

export function registeredBoard(id: string | null): id is Board {
  return !!id && (!!session?.registered.has(id) || active?.id === id);
}

export function registeredIds() {
  return [...(session?.registered ?? [])].filter(registeredBoard);
}

export async function selectSharedBoard(board: Board) {
  if (session && session.id !== board) {
    if (!session.select) throw Error("Connect the native runner for " + board + ".");
    await session.select(board);
  }
}

export function setNativeBoard(id: Board, inventory?: Inventory, view?: BoardView, ids: string[] = [], select?: SelectBoard) {
  session = { id, registered: new Set(ids), select };
  active = inventory ? { id, inventory, view } : undefined;
  for (const resolve of waiting) resolve();
  waiting.clear();
}

export function nativeBoard(id: string) {
  return active?.id === id ? active : undefined;
}

export function pinLabel(board: Board, pin: number) {
  const native = nativeBoard(board);
  return native ? native.inventory.pins.find(p => p.gpio === pin)?.name : builtInLabel(board, pin);
}
