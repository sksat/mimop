export interface Point { x: number; y: number }
export interface View extends Point { scale: number }

// Origins are the centre of the drawing and its fitted position on the surface.
export function toBoard(v: View, p: Point): Point {
  return { x: (p.x - v.x) / v.scale, y: (p.y - v.y) / v.scale };
}

export function toSurface(v: View, p: Point): Point {
  return { x: p.x * v.scale + v.x, y: p.y * v.scale + v.y };
}

export function zoomAt(v: View, anchor: Point, factor: number): View {
  const scale = Math.min(4, Math.max(0.5, v.scale * factor));
  const moved = toSurface({ ...v, scale }, toBoard(v, anchor));
  return { x: v.x + anchor.x - moved.x, y: v.y + anchor.y - moved.y, scale };
}

export function constrain(v: View, width: number, height: number, artWidth: number, artHeight: number): View {
  function limit(offset: number, span: number, art: number) {
    const bound = Math.max(0, (span + art * v.scale) / 2 - 32);
    return Math.max(-bound, Math.min(bound, offset));
  }
  return { x: limit(v.x, width, artWidth), y: limit(v.y, height, artHeight), scale: v.scale };
}
