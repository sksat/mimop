import type { Point, Scene, Size } from "./boardView";

export type Side = "left" | "right" | "bottom";
/** The end of a wire at the board, relative to the centre of the board. */
export interface Anchor extends Point { side: Side }
export interface PartBox extends Size { pins: { pin: string; y: number }[]; control: boolean }
export interface PlacedPart extends Point { side: "left" | "right" }
export interface PartsLayout { scene: Scene; parts: PlacedPart[] }

const GAP = 90;
const STACK = 28;

/** Puts every part on the side of the board that has most of its pins, in the order of those pins. */
export function wiredLayout(board: Size, anchors: ReadonlyMap<string, Anchor>, boxes: readonly PartBox[]): PartsLayout {
  const columns = { left: [] as number[], right: [] as number[] };
  const height = (index: number) => {
    const ends = boxes[index].pins.flatMap(({ pin }) => anchors.get(pin)?.y ?? []);
    return ends.length ? ends.reduce((a, b) => a + b, 0) / ends.length : 0;
  };
  boxes.forEach((box, index) => {
    const left = box.pins.filter(({ pin }) => anchors.get(pin)?.side === "left").length;
    columns[left * 2 > box.pins.length ? "left" : "right"].push(index);
  });
  const size = (column: number[]) => ({
    width: Math.max(0, ...column.map(i => boxes[i].width)),
    height: column.reduce((sum, i) => sum + boxes[i].height + STACK, -STACK),
  });
  const left = size(columns.left), right = size(columns.right);
  const before = columns.left.length ? left.width + GAP : 0;
  const after = columns.right.length ? right.width + GAP : 0;
  const width = before + board.width + after;
  const boardX = (before - after) / 2;
  const parts: PlacedPart[] = [];
  for (const side of ["left", "right"] as const) {
    const column = columns[side].sort((a, b) => height(a) - height(b));
    let y = -(side === "left" ? left : right).height / 2;
    for (const index of column) {
      const box = boxes[index];
      const offset = board.width / 2 + GAP + box.width / 2;
      parts[index] = { side, x: boardX + (side === "left" ? -offset : offset), y: y + box.height / 2 };
      y += box.height + STACK;
    }
  }
  const centre = { x: 0, y: 0 };
  return { scene: { width, height: Math.max(board.height, left.height, right.height), board: { x: boardX, y: 0 }, parts: centre }, parts };
}

/** Stacks the parts without the board, for surfaces too narrow for both. Buttons and joysticks share a row. */
export function compactLayout(boxes: readonly PartBox[]): PartsLayout {
  const rows: number[][] = [];
  boxes.forEach((box, index) => { if (!box.control) rows.push([index]); });
  const controls = boxes.flatMap((box, index) => box.control ? [index] : []);
  if (controls.length) rows.push(controls);
  const rowWidth = (row: number[]) => row.reduce((sum, i) => sum + boxes[i].width + STACK, -STACK);
  const rowHeight = (row: number[]) => Math.max(...row.map(i => boxes[i].height));
  const width = Math.max(...rows.map(rowWidth));
  const height = rows.reduce((sum, row) => sum + rowHeight(row) + STACK, -STACK);
  const parts: PlacedPart[] = [];
  let y = -height / 2;
  for (const row of rows) {
    let x = -rowWidth(row) / 2;
    for (const index of row) {
      parts[index] = { side: "right", x: x + boxes[index].width / 2, y: y + rowHeight(row) / 2 };
      x += boxes[index].width + STACK;
    }
    y += rowHeight(row) + STACK;
  }
  const centre = { x: 0, y: 0 };
  return { scene: { width, height, board: centre, parts: centre }, parts };
}

/** Draws a wire from a board pin to a part pin. Both leave their edge at a right angle. */
export function wirePath(from: Anchor, to: Point, side: "left" | "right", boardBottom: number, lane: number) {
  const inward = side === "left" ? 1 : -1;
  if (from.side === side) {
    const reach = Math.abs(to.x - from.x) * 0.55;
    return `M${from.x} ${from.y}C${from.x - inward * reach} ${from.y} ${to.x + inward * reach} ${to.y} ${to.x} ${to.y}`;
  }
  // The pin is on another edge, so the wire goes round the bottom of the board.
  const step = 5 * lane;
  const below = boardBottom + 14 + step;
  const start = from.side === "bottom" ? "" : `H${from.x + (from.side === "left" ? -1 : 1) * (12 + step)}`;
  return `M${from.x} ${from.y}${start}V${below}H${to.x + inward * (16 + step)}V${to.y}H${to.x}`;
}
