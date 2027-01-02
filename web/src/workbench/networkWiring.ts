import type { ComponentSignal } from "../connected/busComponents";
import type { NetworkPlan } from "../samples";
import type { Point, Size } from "./boardView";
import { rounded, type Side } from "./wiring";

/** The end of a wire, on the surface that all boards share. */
export interface WireEnd extends Point {
  side: Side;
  /** The board with its labels and components, which a wire goes around. */
  box: Point & Size;
}

const LANE = 9;
const MARGIN = 16;
const edge = ({ side, box }: WireEnd) => box.x + (side === "left" ? -1 : 1) * box.width / 2;
const top = ({ box }: WireEnd) => box.y - box.height / 2;
const bottom = ({ box }: WireEnd) => box.y + box.height / 2;

/** The pins of a board that the project connects to other boards, as the drawing marks them. */
export function networkMarks({ wires }: Pick<NetworkPlan, "wires">, id: string) {
  const marks = new Map<string, ComponentSignal & { control: true }>();
  for (const wire of wires) for (const [board, pin] of wire) {
    if (board !== id) continue;
    const others = wire.filter(end => end[0] !== board || end[1] !== pin).map(end => end.join(" "));
    marks.set(pin, { pin, signal: `Wire to ${others.join(" and ")}`, linked: true, reason: null, control: true });
  }
  return marks;
}

/** Leads each pair of ends around the boards between them. */
export function networkPaths(wires: readonly (readonly [WireEnd, WireEnd])[]): string[] {
  const ends = wires.flat();
  // Wires of one side go up beside each other, the lowest pin on the outside.
  const beside = (end: WireEnd) => ends.filter(other =>
    other.box === end.box && other.side === end.side && other.y < end.y).length;
  const order = wires.map((_, index) => index).sort((a, b) => wires[a][0].y - wires[b][0].y);
  const paths: string[] = [];
  order.forEach((index, lane) => {
    const pair = wires[index];
    const [a, b] = pair;
    const gap = MARGIN + lane * LANE;
    if (a.side === "bottom" || b.side === "bottom") {
      const y = Math.max(bottom(a), bottom(b)) + gap;
      paths[index] = rounded([a, { x: a.x, y }, { x: b.x, y }, b]);
      return;
    }
    const [left, right] = edge(a) <= edge(b) ? pair : [b, a];
    if (left.side === "right" && right.side === "left") {
      const x = (edge(left) + edge(right) + (2 * lane + 1 - wires.length) * LANE) / 2;
      paths[index] = rounded([a, { x, y: a.y }, { x, y: b.y }, b]);
      return;
    }
    const out = (end: WireEnd) => edge(end) + (end.side === "left" ? -1 : 1) * (MARGIN + beside(end) * LANE);
    const y = Math.min(top(a), top(b)) - gap;
    paths[index] = rounded([a, { x: out(a), y: a.y }, { x: out(a), y }, { x: out(b), y }, { x: out(b), y: b.y }, b]);
  });
  return paths;
}
