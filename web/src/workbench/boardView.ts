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

// 100% uses a stable drawing size. CSS still sizes the untransformed SVG to
// lay out the footer, so cancel its responsive scale when applying the view.
export function fitDrawing(surfaceWidth: number, unit: number, width: number, height: number, font: number, tag: number, fitConnector = false) {
  const nominal = Math.min(2, 640 / height, 600 / width);
  const available = Math.min(unit, surfaceWidth / (width + 8.5 * tag));
  // Growing further would push the RJ45 at the end of the board off the surface.
  const readable = Math.min(font ? 10 / font : 0, fitConnector ? available * 1.08 : Infinity);
  const fit = Math.max(0.5, Math.min(4, Math.max(available, readable) / nominal));
  return { width: width * nominal, height: height * nominal, correction: nominal / unit, fit };
}

export interface Size { width: number; height: number }
export interface Scene extends Size { board: Point; components: Point }

export function fitInto(content: Size, width: number, height: number) {
  return Math.min(4, (width - 24) / content.width, (height - 24) / content.height);
}
