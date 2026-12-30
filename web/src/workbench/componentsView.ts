import type { Arrangement } from "./arrangement";
import { type Point, type Scene, type Size } from "./boardView";
import { around, arrangedAbove, arrangedLayout, compactLayout, facingSide, wiredLayout, wirePath, wiresAbove, type Anchor, type ComponentBox, type Side } from "./wiring";

// Distinct on the light and the dark surface.
const COLORS = ["#e0a100", "#2f7fe0", "#1f9d55", "#d6457f", "#8a5cd6", "#e06a1c", "#12a0a8", "#8b6b4a"];

/** Reads the ends that the drawing marks, relative to its centre at 100%. */
function boardAnchors(art: HTMLElement, board: Size) {
  const box = art.getBoundingClientRect();
  const anchors = new Map<string, Anchor>();
  for (const end of art.querySelectorAll<SVGGElement>("[data-wire]")) {
    const matrix = end.ownerSVGElement?.getScreenCTM?.();
    if (!matrix || !matrix.a) continue;
    const scale = matrix.a * end.ownerSVGElement!.viewBox.baseVal.width / board.width;
    const point = new DOMPoint(Number(end.dataset.x), Number(end.dataset.y)).matrixTransform(matrix);
    anchors.set(end.dataset.wire!, {
      side: end.dataset.side as Side,
      x: (point.x - box.x - box.width / 2) / scale,
      y: (point.y - box.y - box.height / 2) / scale,
    });
  }
  return anchors;
}

function measureComponents(elements: readonly HTMLElement[], pins: readonly HTMLElement[][]) {
  return elements.map((element, index): ComponentBox => ({
    width: element.offsetWidth,
    height: element.offsetHeight,
    control: element.dataset.control !== undefined,
    at: element.dataset.x === undefined ? undefined : { x: Number(element.dataset.x), y: Number(element.dataset.y) },
    pins: pins[index].map(pin => ({
      pin: pin.dataset.pin!,
      x: pin.offsetLeft + pin.offsetWidth / 2 - element.offsetWidth / 2,
      y: pin.offsetTop + pin.offsetHeight / 2 - element.offsetHeight / 2,
    })),
  }));
}

export const BOARD = "board";
export const movedId = (element: HTMLElement) => element.dataset.component ?? BOARD;

export interface PlacedScene extends Scene {
  /** What to show at first: the scene, or all of its things where the user put them. */
  content: Point & Size;
}

/** Places the components around the board and draws their wires, or places the components alone. */
export function placeComponents(art: HTMLElement, components: HTMLElement, board: Size, alone: false | Size, arrangement: Arrangement): PlacedScene {
  const moves = alone ? arrangement.compact : arrangement.all;
  const elements = Array.from(components.querySelectorAll<HTMLElement>(".component"));
  const anchors = boardAnchors(art, board);
  const pins = elements.map(element => Array.from(element.querySelectorAll<HTMLElement>("[data-pin]")));
  pins.flat().forEach(pin => pin.toggleAttribute("data-wired", !alone && anchors.has(pin.dataset.pin!)));
  // The pins of a component above the board are along its lower edge, which changes its size.
  function face(index: number, side: string) {
    elements[index].dataset.side = side;
    for (const pin of pins[index]) pin.style.order = side === "above" ? String(pinOrder(anchors.get(pin.dataset.pin!))) : "";
  }
  const arranged = !alone && elements.every(element => element.dataset.x !== undefined);
  elements.forEach((_, index) => face(index, arranged ? "above" : "right"));
  let boxes = measureComponents(elements, pins);
  const panel = arrangedLayout(boxes);
  const { scene, components: placed } =
    alone ? (panel ?? compactLayout(boxes))
    : panel ? arrangedAbove(board, panel, anchors, boxes)
    : wiredLayout(board, anchors, boxes);
  // Anchor a partial arrangement to its first placed centre. Automatic
  // components keep their view-specific places in the remaining layout.
  const boardAt = !alone && arrangement.at.board;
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
  if (!alone) scene.board = { x: scene.board.x + boardMove.x, y: scene.board.y + boardMove.y };
  elements.forEach((element, index) => {
    const component = placed[index], { x, y } = offset(movedId(element));
    component.x += x;
    component.y += y;
    if (!alone && (custom || moves.has(movedId(element)) || moves.has(BOARD))) component.side = facingSide(component, { ...scene.board, ...board });
    face(index, component.side);
  });
  boxes = measureComponents(elements, pins);
  const wires = document.createDocumentFragment();
  const ends: { from: Anchor; to: Point; pin: HTMLElement; path?: string; colour: string }[] = [];
  const lanes = placed.flatMap(({ side }, index) => side === "above" ? [] :
    boxes[index].pins.filter(({ pin }) => anchors.has(pin) && anchors.get(pin)!.side !== side)).length;
  let lane = 0;
  elements.forEach((element, index) => {
    const { x, y, side } = placed[index];
    const { width, height } = boxes[index];
    element.style.left = x - width / 2 + "px";
    element.style.top = y - height / 2 + "px";
    if (alone) return;
    boxes[index].pins.forEach((pin, i) => {
      const end = anchors.get(pin.pin);
      if (!end) return;
      const from = { side: end.side, x: scene.board.x + end.x, y: scene.board.y + end.y };
      const common = { from, pin: pins[index][i], colour: COLORS[i % COLORS.length] };
      if (side === "above") ends.push({ ...common, to: { x: x + pin.x!, y: y + height / 2 } });
      else {
        const to = { x: x + (side === "left" ? width : -width) / 2, y: y + pin.y };
        ends.push({ ...common, to, path: wirePath(from, to, side, { ...scene.board, ...board }, from.side === side ? 0 : lane++, lanes) });
      }
    });
  });
  const upward = ends.filter(({ path }) => !path);
  wiresAbove(upward, { ...scene.board, ...board }).forEach((path, index) => { upward[index].path = path; });
  ends.forEach(({ pin, path = "", colour }) => {
    for (const name of ["casing", "wire"]) {
      const line = document.createElementNS("http://www.w3.org/2000/svg", "path");
      line.setAttribute("class", name);
      line.setAttribute("d", path);
      if (name === "wire") {
        line.setAttribute("stroke", colour);
        line.setAttribute("data-linked", pin.dataset.linked!);
      }
      wires.append(line);
    }
  });
  const drawing = components.querySelector<SVGSVGElement>(".component-wires")!;
  drawing.replaceChildren(wires);
  {
    const centres: Record<string,Point> = {};
    if (alone) arrangement.compactCentres = centres;
    else arrangement.centres = Object.assign(centres,{board:scene.board});
    elements.forEach((element,i) => {
      const {x,y} = placed[i];
      centres[movedId(element)] = {x,y};
    });
  }
  if (!moves.size && !custom) return { ...scene, content: { x: 0, y: 0, width: scene.width, height: scene.height } };
  const extent = alone ? undefined : drawing.getBBox?.();
  const content = around([
    ...placed.map((component, index) => ({ x: component.x, y: component.y, width: boxes[index].width, height: boxes[index].height })),
    ...(alone ? [] : [{ ...scene.board, ...board }]),
    ...(extent?.width ? [{ x: extent.x + extent.width / 2, y: extent.y + extent.height / 2, width: extent.width, height: extent.height }] : []),
  ]);
  // The origin stays where it is, so that nothing jumps while the user moves a thing.
  const width = Math.abs(content.x) * 2 + content.width, height = Math.abs(content.y) * 2 + content.height;
  return { ...scene, width, height, content };
}

/** Wires cross least when the lowest pin on the left side and the highest on the right come first. */
function pinOrder(end: Anchor | undefined) {
  return Math.round(end ? (end.side === "left" ? -end.y : end.y) : 0);
}
