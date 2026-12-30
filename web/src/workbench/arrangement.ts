import type { Point } from "./boardView";

type Positions = Record<string, Point>;
/** Centres that the project gives, and what the user moved after that. */
export interface Layout {
  at: Positions;
  moves: Positions;
}

export function decodeLayout(text: string): Layout {
  const value = JSON.parse(text);
  function valid(points: unknown) {
    return (
      points &&
      typeof points === "object" &&
      !Array.isArray(points) &&
      Object.keys(points).length <= 17 &&
      Object.entries(points).every(
        ([id, p]) => id.length <= 128 && Number.isFinite(p?.x) && Number.isFinite(p?.y),
      )
    );
  }
  if (!valid(value?.at) || !valid(value.moves)) throw Error("Invalid project layout.");
  return value;
}

export class Arrangement {
  readonly at: Positions;
  readonly moves: Map<string, Point>;
  // Measured centres are needed only when exporting an automatic arrangement.
  centres: Positions = {};
  constructor(layout?: Partial<Layout>) {
    this.at = layout?.at ?? {};
    this.moves = new Map(Object.entries(layout?.moves ?? {}));
    this.notify();
  }

  private listeners = new Set<() => void>();
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  private text = "";
  /** The moves as text, which React compares. */
  snapshot = () => this.text;
  private notify() {
    this.text = this.moves.size ? JSON.stringify([...this.moves].sort()) : "";
    this.listeners.forEach(notify => notify());
  }

  move(id: string, delta: Point) {
    const from = this.moves.get(id) ?? { x: 0, y: 0 };
    const point = { x: from.x + delta.x, y: from.y + delta.y };
    if (point.x || point.y) this.moves.set(id, point);
    else this.moves.delete(id);
    this.notify();
  }

  reset() {
    this.moves.clear();
    this.notify();
  }

  exportPositions(): Positions {
    return this.moves.size ? this.centres : this.at;
  }

  save(): Layout | undefined {
    if (!Object.keys(this.at).length && !this.moves.size) return;
    return { at: this.at, moves: Object.fromEntries(this.moves) };
  }
}
