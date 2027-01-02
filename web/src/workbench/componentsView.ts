import { BOARD, type Arrangement } from "./arrangement";
import { type Point, type Scene, type Size } from "./boardView";
import { around, arrangedAbove, arrangedLayout, facingSide, nearestRail, wiredLayout, wirePath, wiresAbove, type Anchor, type ComponentBox, type Side } from "./wiring";

// Distinct on the light and the dark surface.
export const COLORS = ["#e0a100", "#2f7fe0", "#1f9d55", "#d6457f", "#8a5cd6", "#e06a1c", "#12a0a8", "#8b6b4a"];

/** Reads the ends that the drawing marks, relative to its centre at 100%. */
export function boardAnchors(art: HTMLElement, board: Size) {
  const box = art.getBoundingClientRect();
  const anchors = new Map<string, Anchor>();
  const rails = new Map<string, Anchor[]>();
  for (const end of art.querySelectorAll<SVGGElement>("[data-wire]")) {
    const matrix = end.ownerSVGElement?.getScreenCTM?.();
    if (!matrix || !matrix.a) continue;
    const scale = matrix.a * end.ownerSVGElement!.viewBox.baseVal.width / board.width;
    const at = (x: number, y: number) => {
      const point = new DOMPoint(x, y).matrixTransform(matrix);
      return { x: (point.x - box.x - box.width / 2) / scale, y: (point.y - box.y - box.height / 2) / scale };
    };
    const { wire, side, x, y, lead } = end.dataset;
    const anchor = { side: side as Side, ...at(Number(x), Number(y)), lead: lead?.split(" ").map(point => at(...point.split(",").map(Number) as [number, number])) };
    if (/^(GND|3V3|5V)$/.test(wire!)) rails.set(wire!, [...rails.get(wire!) ?? [], anchor]);
    else anchors.set(wire!, anchor);
  }
  return { anchors, rails };
}

/** A component uses the nearest pin of a supply, so that pin belongs to the component. */
function wireRails(anchors: Map<string, Anchor>, rails: ReadonlyMap<string, Anchor[]>, pins: readonly HTMLElement[][]) {
  pins.forEach((list, index) => {
    const signals = list.flatMap(pin => anchors.get(pin.dataset.pin!) ?? []);
    for (const pin of list) {
      const rail = pin.dataset.rail !== undefined && nearestRail(rails.get(pin.dataset.pin!) ?? [], signals);
      if (rail) anchors.set(pinKey(pin, index), rail);
    }
  });
}
const pinKey = ({ dataset }: HTMLElement, component: number) => dataset.rail === undefined ? dataset.pin! : `${dataset.pin}#${component}`;

function measureComponents(elements: readonly HTMLElement[], pins: readonly HTMLElement[][]) {
  return elements.map((element, index): ComponentBox => ({
    width: element.offsetWidth,
    height: element.offsetHeight,
    at: element.dataset.x === undefined ? undefined : { x: Number(element.dataset.x), y: Number(element.dataset.y) },
    pins: pins[index].map(pin => ({
      pin: pinKey(pin, index),
      x: pin.offsetLeft + pin.offsetWidth / 2 - element.offsetWidth / 2,
      y: pin.offsetTop + pin.offsetHeight / 2 - element.offsetHeight / 2,
    })),
  }));
}

export const movedId = (element: HTMLElement) => element.dataset.component ?? BOARD;

export interface PlacedScene extends Scene {
  /** What to show at first: the scene, or all of its things where the user put them. */
  content: Point & Size;
}

/** Places the components around the board and draws their wires. */
export function placeComponents(art: HTMLElement, components: HTMLElement, board: Size, arrangement: Arrangement): PlacedScene {
  const moves = arrangement.moves;
  const elements = Array.from(components.querySelectorAll<HTMLElement>(".component"));
  const { anchors, rails } = boardAnchors(art, board);
  const pins = elements.map(element => Array.from(element.querySelectorAll<HTMLElement>("[data-pin]")));
  wireRails(anchors, rails, pins);
  pins.forEach((list, index) => list.forEach(pin => pin.toggleAttribute("data-wired", anchors.has(pinKey(pin, index)))));
  // The pins of a component above the board are along its lower edge, which changes its size.
  function face(index: number, side: string) {
    elements[index].dataset.side = side;
    // The pins of a chip keep the order of its module.
    const ordered = side === "above" || elements[index].dataset.control !== undefined;
    for (const pin of pins[index]) {
      const end = ordered ? anchors.get(pinKey(pin, index)) : undefined;
      pin.style.order = end ? String(side === "above" ? pinOrder(end) : Math.round(end.y)) : "";
    }
  }
  const arranged = elements.every(element => element.dataset.x !== undefined);
  elements.forEach((_, index) => face(index, arranged ? "above" : "right"));
  let boxes = measureComponents(elements, pins);
  const panel = arrangedLayout(boxes);
  const { scene, components: placed } =
    panel ? arrangedAbove(board, panel, anchors, boxes) : wiredLayout(board, anchors, boxes);
  // Anchor a partial arrangement to its first placed centre. Automatic
  // components keep their places in the remaining layout.
  const boardAt = arrangement.at.board;
  const anchor = boxes.findIndex(box => box.at);
  const custom = !!boardAt || (!panel && anchor >= 0);
  if (custom && anchor >= 0) {
    const at = boardAt || boxes[anchor].at!;
    const origin = boardAt ? scene.board : placed[anchor];
    const dx = origin.x - at.x, dy = origin.y - at.y;
    boxes.forEach((box,i) => {
      if (box.at) Object.assign(placed[i], {x:box.at.x+dx,y:box.at.y+dy});
    });
  }
  const offset = (id: string) => moves.get(id) ?? { x: 0, y: 0 };
  const boardMove = offset(BOARD);
  scene.board = { x: scene.board.x + boardMove.x, y: scene.board.y + boardMove.y };
  elements.forEach((element, index) => {
    const component = placed[index], id = movedId(element), held = arrangement.held.get(id);
    if (held) {
      arrangement.held.delete(id);
      const now = offset(id);
      arrangement.move(id, { x: scene.board.x + held.x - component.x - now.x, y: scene.board.y + held.y - component.y - now.y });
    }
    const { x, y } = offset(id);
    component.x += x;
    component.y += y;
    if (custom || moves.has(movedId(element)) || moves.has(BOARD)) component.side = facingSide(component, { ...scene.board, ...board });
    face(index, component.side);
  });
  boxes = measureComponents(elements, pins);
  const wires = document.createDocumentFragment();
  const ends: { from: Anchor; to: Point; pin: HTMLElement; path?: string; colour?: string }[] = [];
  const lanes = placed.flatMap(({ side }, index) => side === "above" ? [] :
    boxes[index].pins.filter(({ pin }) => anchors.has(pin) && anchors.get(pin)!.side !== side)).length;
  let lane = 0;
  elements.forEach((element, index) => {
    const { x, y, side } = placed[index];
    const { width, height } = boxes[index];
    element.style.left = x - width / 2 + "px";
    element.style.top = y - height / 2 + "px";
    boxes[index].pins.forEach((pin, i) => {
      const end = anchors.get(pin.pin);
      if (!end) return;
      const onBoard = ({ x, y }: Point) => ({ x: scene.board.x + x, y: scene.board.y + y });
      const from = { side: end.side, ...onBoard(end), lead: end.lead?.map(onBoard) };
      const common = { from, pin: pins[index][i], colour: pin.pin.includes("#") ? undefined : COLORS[i % COLORS.length] };
      if (side === "above") ends.push({ ...common, to: { x: x + pin.x!, y: y + height / 2 } });
      else {
        const to = { x: x + (side === "left" ? width : -width) / 2, y: y + pin.y };
        ends.push({ ...common, to, path: wirePath(from, to, side, { ...scene.board, ...board }, from.side === side ? 0 : lane++, lanes) });
      }
    });
  });
  const upward = ends.filter(({ path }) => !path);
  wiresAbove(upward, { ...scene.board, ...board }).forEach((path, index) => { upward[index].path = path; });
  ends.forEach(({ from, pin, path = "", colour }) => {
    for (const name of ["casing", "wire"]) {
      const line = document.createElementNS("http://www.w3.org/2000/svg", "path");
      line.setAttribute("class", name);
      line.setAttribute("d", from.lead ? `M${[...from.lead, from].map(({ x, y }) => `${x} ${y}`).join("L")}${path}` : path);
      if (name === "wire") {
        if (colour) line.setAttribute("stroke", colour);
        else line.setAttribute("data-rail", pin.dataset.pin!);
        line.setAttribute("data-linked", pin.dataset.linked!);
      }
      wires.append(line);
    }
  });
  const drawing = components.querySelector<SVGSVGElement>(".component-wires")!;
  drawing.replaceChildren(wires);
  arrangement.centres = { board: scene.board };
  elements.forEach((element, i) => {
    const { x, y } = placed[i];
    arrangement.centres[movedId(element)] = { x, y };
  });
  if (!moves.size && !custom) return { ...scene, content: { x: 0, y: 0, width: scene.width, height: scene.height } };
  const extent = drawing.getBBox?.();
  const content = around([
    ...placed.map((component, index) => ({ x: component.x, y: component.y, width: boxes[index].width, height: boxes[index].height })),
    { ...scene.board, ...board },
    ...(extent?.width ? [{ x: extent.x + extent.width / 2, y: extent.y + extent.height / 2, width: extent.width, height: extent.height }] : []),
  ]);
  // The origin stays where it is, so that nothing jumps while the user moves a thing.
  const width = Math.abs(content.x) * 2 + content.width, height = Math.abs(content.y) * 2 + content.height;
  return { ...scene, width, height, content };
}

/** Wires cross least when the lowest pin on the left side and the highest on the right come first. */
function pinOrder(end: Anchor) {
  return Math.round(end.side === "left" ? -end.y : end.y);
}
