interface Point {
  x: number;
  y: number;
}
interface Size {
  width: number;
  height: number;
}
interface Box {
  at: Point;
  size: Size;
}
export interface BoardView {
  version: 1;
  name: string;
  size: Size;
  background: { kind: "outline"; color: string } | { kind: "image"; data: string };
  pins: {
    name: string;
    gpio?: number;
    kind: "gpio" | "ground" | "power";
    at: Point;
    number: string;
    side: "left" | "right";
  }[];
  leds: { index: number; name?: string; color: string; shape: "circle" | "square"; at: Point }[];
  buttons: (Box & { name: string })[];
  connectors: (Box & { kind: "usb" | "rj45" })[];
  uarts: { port: number; label?: string }[];
}

const fields = (value: object, keys: string[]) => Object.keys(value).every((key) => keys.includes(key));
const label = (s: string) =>
  typeof s === "string" && s.trim().length > 0 && new TextEncoder().encode(s).length <= 64 && !/\p{Cc}/u.test(s);
const color = (s: string) => typeof s === "string" && /^#[\da-f]{6}$/i.test(s);
const index = (n: unknown, max: number) => typeof n === "number" && Number.isInteger(n) && n >= 0 && n < max;
const size = (s: Size) =>
  fields(s, ["width", "height"]) && [s.width, s.height].every((n) => Number.isFinite(n) && n >= 0.1 && n <= 500);

export function parseBoardView(value: unknown): BoardView {
  const v = value as BoardView;
  if (
    !fields(v, ["version", "name", "size", "background", "pins", "leds", "buttons", "connectors", "uarts"]) ||
    v.version !== 1 ||
    !label(v.name) ||
    !size(v.size)
  )
    throw Error("Invalid board version, name or size");
  const b = v.background;
  if (
    !(
      (b.kind === "outline" && fields(b, ["kind", "color"]) && color(b.color)) ||
      (b.kind === "image" &&
        fields(b, ["kind", "data"]) &&
        typeof b.data === "string" &&
        b.data.length <= 349550 &&
        /^data:image\/(svg\+xml|png);base64,[A-Za-z0-9+/]+={0,2}$/.test(b.data) &&
        b.data.split(",")[1].length <= 349524 &&
        b.data.split(",")[1].length % 4 === 0)
    )
  )
    throw Error("Invalid board background");
  const point = (p: Point) =>
    fields(p, ["x", "y"]) &&
    Number.isFinite(p.x) &&
    Number.isFinite(p.y) &&
    p.x >= 0 &&
    p.y >= 0 &&
    p.x <= v.size.width &&
    p.y <= v.size.height;
  const box = (p: Box) =>
    point(p.at) &&
    size(p.size) &&
    p.at.x + p.size.width <= v.size.width &&
    p.at.y + p.size.height <= v.size.height;
  function list<T>(items: T[], max: number, key: keyof T | ((item: T) => string), valid: (item: T) => boolean) {
    if (
      !Array.isArray(items) ||
      items.length > max ||
      !items.every(valid) ||
      new Set(items.map((i) => typeof key === "function" ? key(i) : i[key])).size !== items.length
    )
      throw Error("Invalid board item: " + String(key));
  }
  list(
    v.pins,
    256,
    (p) => `${p.at.x},${p.at.y}`,
    (p) =>
      fields(p, ["name", "number", "at", "kind", "side", "gpio"]) &&
      label(p.name) &&
      label(p.number) &&
      point(p.at) &&
      ["left", "right"].includes(p.side) &&
      (p.kind === "gpio" ? index(p.gpio, 128) : ["power", "ground"].includes(p.kind) && p.gpio === undefined),
  );
  list(
    v.leds,
    4,
    "index",
    (l) =>
      fields(l, ["index", "name", "at", "color", "shape"]) &&
      index(l.index, 4) &&
      (l.name === undefined || label(l.name)) &&
      point(l.at) &&
      color(l.color) &&
      ["circle", "square"].includes(l.shape),
  );
  list(v.buttons, 32, "name", (b) => fields(b, ["name", "at", "size"]) && box(b) && label(b.name));
  list(
    v.connectors,
    2,
    "kind",
    (c) => fields(c, ["kind", "at", "size"]) && box(c) && ["usb", "rj45"].includes(c.kind),
  );
  list(
    v.uarts,
    8,
    "port",
    (u) => fields(u, ["port", "label"]) && index(u.port, 8) && (u.label === undefined || label(u.label)),
  );
  return v;
}
