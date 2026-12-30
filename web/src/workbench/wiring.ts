import type { Point, Scene, Size } from "./boardView";

export type Side = "left" | "right" | "bottom";
export type ComponentSide = "left" | "right" | "above";
/** The end of a wire at the board, relative to the centre of the board. */
export interface Anchor extends Point { side: Side }
export interface ComponentBox extends Size {
  pins: { pin: string; x?: number; y: number }[];
  control: boolean;
  /** The centre that the project gives this component, relative to the other components. */
  at?: Point;
}
/** The side of the board on which a component lies. */
export interface PlacedComponent extends Point { side: ComponentSide }
export interface ComponentsLayout { scene: Scene; components: PlacedComponent[] }

const GAP = 90;
const STACK = 28;

/** Puts every component on the side of the board that has most of its pins, in the order of those pins. */
export function wiredLayout(board: Size, anchors: ReadonlyMap<string, Anchor>, boxes: readonly ComponentBox[]): ComponentsLayout {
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
  const components: PlacedComponent[] = [];
  for (const side of ["left", "right"] as const) {
    const column = columns[side].sort((a, b) => height(a) - height(b));
    let y = -(side === "left" ? left : right).height / 2;
    for (const index of column) {
      const box = boxes[index];
      const offset = board.width / 2 + GAP + box.width / 2;
      components[index] = { side, x: boardX + (side === "left" ? -offset : offset), y: y + box.height / 2 };
      y += box.height + STACK;
    }
  }
  const centre = { x: 0, y: 0 };
  return { scene: { width, height: Math.max(board.height, left.height, right.height), board: { x: boardX, y: 0 }, components: centre }, components };
}

/** Stacks the components without the board, for surfaces too narrow for both. Buttons and joysticks share a row. */
export function compactLayout(boxes: readonly ComponentBox[]): ComponentsLayout {
  const rows: number[][] = [];
  boxes.forEach((box, index) => { if (!box.control) rows.push([index]); });
  const controls = boxes.flatMap((box, index) => box.control ? [index] : []);
  if (controls.length) rows.push(controls);
  const rowWidth = (row: number[]) => row.reduce((sum, i) => sum + boxes[i].width + STACK, -STACK);
  const rowHeight = (row: number[]) => Math.max(...row.map(i => boxes[i].height));
  const width = Math.max(...rows.map(rowWidth));
  const height = rows.reduce((sum, row) => sum + rowHeight(row) + STACK, -STACK);
  const components: PlacedComponent[] = [];
  let y = -height / 2;
  for (const row of rows) {
    let x = -rowWidth(row) / 2;
    for (const index of row) {
      components[index] = { side: "above", x: x + boxes[index].width / 2, y: y + rowHeight(row) / 2 };
      x += boxes[index].width + STACK;
    }
    y += rowHeight(row) + STACK;
  }
  const centre = { x: 0, y: 0 };
  return { scene: { width, height, board: centre, components: centre }, components };
}

/** The components where the project puts them. Undefined unless it places all of them. */
export function arrangedLayout(boxes: readonly ComponentBox[]): ComponentsLayout | undefined {
  if (!boxes.length || boxes.some(({ at }) => !at)) return undefined;
  const edge = (pick: (at: Point, box: ComponentBox) => number, most: typeof Math.min) => most(...boxes.map(box => pick(box.at!, box)));
  const left = edge((at, box) => at.x - box.width / 2, Math.min), right = edge((at, box) => at.x + box.width / 2, Math.max);
  const top = edge((at, box) => at.y - box.height / 2, Math.min), bottom = edge((at, box) => at.y + box.height / 2, Math.max);
  const centre = { x: 0, y: 0 };
  return {
    scene: { width: right - left, height: bottom - top, board: centre, components: centre },
    components: boxes.map(({ at }) => ({ side: "above", x: at!.x - (left + right) / 2, y: at!.y - (top + bottom) / 2 })),
  };
}

/** The arranged components above the board, with just the room that their wires need around it. */
export function arrangedAbove(board: Size, panel: ComponentsLayout, anchors: ReadonlyMap<string, Anchor>, boxes: readonly ComponentBox[]): ComponentsLayout {
  const wires = boxes.flatMap(({ pins }, index) => pins.flatMap(({ pin, x = 0 }) => {
    const from = anchors.get(pin);
    return from ? [{ from, to: { x: panel.components[index].x + x, y: 0 } }] : [];
  }));
  const count = (side: "left" | "right", across: boolean) =>
    wires.filter(wire => edgeOf(wire) === side && crosses(wire, board) === across).length;
  const around = Math.max(count("left", true), count("right", true));
  const beside = Math.max(count("left", false) + count("right", true), count("right", false) + count("left", true));
  const above = MARGIN + beside * LANE, below = MARGIN + (around && STATUS + around * LANE);
  const width = Math.max(board.width + 2 * (MARGIN + beside * LANE), panel.scene.width);
  const height = panel.scene.height + above + board.height + below;
  return {
    scene: { width, height, board: { x: 0, y: height / 2 - below - board.height / 2 }, components: panel.scene.components },
    components: panel.components.map(component => ({ ...component, y: component.y + (panel.scene.height - height) / 2 })),
  };
}

const LANE = 7;
const MARGIN = 12;
/** The state of the board LED is written below the board. */
const STATUS = 36;
interface Wire { from: Anchor; to: Point }
const edgeOf = ({ from }: Wire) => from.side === "left" ? "left" : "right";
/** Whether the component lies on the other side of the board than the pin. `board.x` is its centre. */
const crosses = (wire: Wire, board: { x?: number; width: number }) =>
  (wire.to.x - (board.x ?? 0)) * (edgeOf(wire) === "left" ? -1 : 1) < -board.width / 4;

/**
 * Leads wires from the edges of the board to components above it. A wire goes up on its own
 * side, or below the board when its component lies on the other side, so that few of them cross.
 */
export function wiresAbove(wires: readonly Wire[], board: Point & Size): string[] {
  const paths: string[] = [];
  const direct = (side: "left" | "right") => wires.filter(wire => edgeOf(wire) === side && !crosses(wire, board));
  for (const side of ["left", "right"] as const) {
    const outside = direct(side === "left" ? "right" : "left").length;
    const out = side === "left" ? -1 : 1;
    const own = wires.map((wire, index) => ({ ...wire, index }))
      .filter(wire => edgeOf(wire) === side);
    // Lower pins take the outer lanes on the way up.
    const near = own.filter(wire => !crosses(wire, board)).sort((a, b) => a.from.y - b.from.y);
    const around = own.filter(wire => crosses(wire, board)).sort((a, b) => b.from.y - a.from.y);
    const edge = board.x + out * board.width / 2;
    const top = board.y - board.height / 2, bottom = board.y + board.height / 2 + STATUS;
    // Wires that turn away from the board have to turn in the opposite order.
    const away = near.map(({ to }, lane) => (to.x - edge) * out > LANE * (lane + 1));
    const turnOf = (lane: number) => away[lane] ? away.slice(lane).filter(Boolean).length : lane + 1;
    near.forEach(({ from, to, index }, lane) => {
      const x = edge + out * LANE * (lane + 1), y = top - LANE * turnOf(lane);
      paths[index] = rounded([from, { x, y: from.y }, { x, y }, { x: to.x, y }, to]);
    });
    around.forEach(({ from, to, index }, lane) => {
      const beside = edge + out * LANE * (near.length + lane + 1), y = bottom + LANE * (lane + 1);
      // Outside the wires that go up on the other side.
      const far = board.x - out * (board.width / 2 + LANE * (outside + lane + 1));
      const turn = top - LANE * (outside + lane + 1);
      paths[index] = rounded([from, { x: beside, y: from.y }, { x: beside, y }, { x: far, y }, { x: far, y: turn }, { x: to.x, y: turn }, to]);
    });
  }
  return paths;
}

/** A line through the points with rounded corners. */
function rounded(points: readonly Point[]) {
  const toward = (a: Point, b: Point, distance: number) => {
    const length = Math.hypot(b.x - a.x, b.y - a.y) || 1;
    return { x: a.x + (b.x - a.x) / length * distance, y: a.y + (b.y - a.y) / length * distance };
  };
  let path = `M${points[0].x} ${points[0].y}`;
  for (let i = 1; i < points.length - 1; i++) {
    const [before, corner, after] = [points[i - 1], points[i], points[i + 1]];
    const radius = Math.min(8, Math.hypot(corner.x - before.x, corner.y - before.y) / 2, Math.hypot(after.x - corner.x, after.y - corner.y) / 2);
    const start = toward(corner, before, radius), end = toward(corner, after, radius);
    path += `L${start.x} ${start.y}Q${corner.x} ${corner.y} ${end.x} ${end.y}`;
  }
  const last = points[points.length - 1];
  return `${path}L${last.x} ${last.y}`;
}

/** The side of the board that faces a component which the user moved to `at`. */
export function facingSide(at: Point, board: Point & Size): ComponentSide {
  if (at.y < board.y - board.height / 2 - GAP / 2) return "above";
  return at.x < board.x ? "left" : "right";
}

/** The smallest box around all given boxes, as its centre and its size. */
export function around(boxes: readonly (Point & Size)[]): Point & Size {
  const left = Math.min(...boxes.map(box => box.x - box.width / 2)), right = Math.max(...boxes.map(box => box.x + box.width / 2));
  const top = Math.min(...boxes.map(box => box.y - box.height / 2)), bottom = Math.max(...boxes.map(box => box.y + box.height / 2));
  return { x: (left + right) / 2, y: (top + bottom) / 2, width: right - left, height: bottom - top };
}

/**
 * Draws a wire from a board pin to a component beside the board. Both leave their edge at a
 * right angle. A wire from another edge goes round the bottom of the board, in its own lane.
 */
export function wirePath(from: Anchor, to: Point, side: "left" | "right", board: Point & Size, lane: number, lanes: number) {
  const inward = side === "left" ? 1 : -1;
  if (from.side === side) {
    const reach = Math.abs(to.x - from.x) * 0.55;
    return `M${from.x} ${from.y}C${from.x - inward * reach} ${from.y} ${to.x + inward * reach} ${to.y} ${to.x} ${to.y}`;
  }
  const step = 5 * lane;
  const below = board.y + board.height / 2 + STATUS + step;
  const start = from.side === "bottom" ? "" : `H${from.x + (from.side === "left" ? -1 : 1) * (12 + step)}`;
  // Beside the component, but not over the board.
  const beside = to.x + inward * (16 + step);
  const clear = board.x - inward * (board.width / 2 + 8 + 5 * (lanes - 1 - lane));
  const rise = side === "left" ? Math.min(beside, clear) : Math.max(beside, clear);
  return `M${from.x} ${from.y}${start}V${below}H${rise}V${to.y}H${to.x}`;
}
