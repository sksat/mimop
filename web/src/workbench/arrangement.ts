import type { Point } from "./boardView";

type Positions = Record<string,Point>;
export interface Layout { at:Positions; only:boolean; all:Positions; compact:Positions }

export function decodeLayout(text:string): Layout {
  const value = JSON.parse(text);
  function valid(points:unknown) {
    return points && typeof points === "object" && !Array.isArray(points) &&
      Object.keys(points).length <= 17 && Object.entries(points).every(([id,p]) =>
        id.length <= 128 && Number.isFinite(p?.x) && Number.isFinite(p?.y));
  }
  if (typeof value?.only !== "boolean" || !valid(value.at) || !valid(value.all) || !valid(value.compact))
    throw Error("Invalid project layout.");
  return value;
}

export class Arrangement {
  readonly at:Positions;
  readonly only:boolean;
  readonly all:Map<string,Point>;
  readonly compact:Map<string,Point>;
  // Measured centres are needed only when exporting an automatic arrangement.
  centres:Positions = {};
  constructor(layout?:Partial<Layout>) {
    this.at = layout?.at ?? {};
    this.only = layout?.only ?? false;
    this.all = new Map(Object.entries(layout?.all ?? {}));
    this.compact = new Map(Object.entries(layout?.compact ?? {}));
  }

  move(id:string, alone:boolean, delta:Point) {
    const view = alone ? this.compact : this.all;
    const from = view.get(id) ?? {x:0,y:0};
    const point = {x:from.x+delta.x,y:from.y+delta.y};
    view.set(id,point);
    if (id !== "board" && this.at[id]) {
      this.all.set(id,point);
      this.compact.set(id,point);
    }
  }

  reset() {
    this.all.clear();
    this.compact.clear();
  }

  save():Layout|undefined {
    if (!this.only && !Object.keys(this.at).length && !this.all.size && !this.compact.size) return;
    return {at:this.at,only:this.only,all:Object.fromEntries(this.all),compact:Object.fromEntries(this.compact)};
  }
}
