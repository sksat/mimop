import { builtinBoards, pinLabel as builtInLabel } from "@sksat/mimop-component-view/data";
import type { BoardView, InventoryPin } from "@sksat/mimop-component-view";
import { isKnownBoard } from "./boards";
import type { Board, BuiltinBoard } from "./wasm";

export interface Inventory {
  stateId?: string;
  pins: InventoryPin[];
  ports: number[];
  leds: number;
  profile: BuiltinBoard;
}

type SelectBoard = (board: Board) => Promise<void>;
let session: { id: Board; select?: SelectBoard; registered: Set<string> } | undefined;
let active: { id: Board; inventory: Inventory; view?: BoardView } | undefined;
const waiting = new Set<() => void>();

export function nativeReady() {
  return session ? Promise.resolve() : new Promise<void>((resolve) => waiting.add(resolve));
}

export function registeredBoard(id: string | null): id is Board {
  return !!id && (!!session?.registered.has(id) || active?.id === id);
}

export function stateBoard(id: string): Board | null {
  if (active?.inventory.stateId === id) return active.id;
  return registeredBoard(id) ? id : null;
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

export function setNativeBoard(
  id: Board,
  inventory?: Inventory,
  view?: BoardView,
  ids: string[] = [],
  select?: SelectBoard,
) {
  session = { id, registered: new Set(ids), select };
  active = inventory ? { id, inventory, view } : undefined;
  for (const resolve of waiting) resolve();
  waiting.clear();
}

export function nativeBoard(id: string) {
  return active?.id === id ? active : undefined;
}

export function isAvr(board: Board) {
  const profile = nativeBoard(board)?.inventory.profile ?? board;
  return builtinBoards.find(({ id }) => id === profile)?.family === "AVR";
}

export function pinLabel(board: Board, pin: number) {
  const native = nativeBoard(board);
  return native
    ? native.inventory.pins.find((p) => p.gpio === pin)?.name
    : isKnownBoard(board)
      ? builtInLabel(board, pin)
      : undefined;
}

export function drawingFor(board: Board) {
  if (isKnownBoard(board)) return { id: board };
  const view = nativeBoard(board)?.view;
  return view && { view };
}
