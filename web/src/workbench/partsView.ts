import { fitInto, type Point, type Scene, type Size } from "./boardView";
import { arrangedAbove, arrangedLayout, compactLayout, wiredLayout, wirePath, wiresAbove, type Anchor, type PartBox, type Side } from "./wiring";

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

function measureParts(elements: readonly HTMLElement[], pins: readonly HTMLElement[][]) {
  return elements.map((element, index): PartBox => ({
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

/** Places the parts around the board and draws their wires, or places the parts alone. Returns the size of the scene. */
export function placeParts(art: HTMLElement, parts: HTMLElement, board: Size, alone: false | Size): Scene {
  const elements = Array.from(parts.querySelectorAll<HTMLElement>(".part"));
  const anchors = boardAnchors(art, board);
  const pins = elements.map(element => Array.from(element.querySelectorAll<HTMLElement>("[data-pin]")));
  pins.flat().forEach(pin => pin.toggleAttribute("data-wired", !alone && anchors.has(pin.dataset.pin!)));
  const arranged = !alone && elements.every(element => element.dataset.x !== undefined);
  // The pins of a part above the board are along its lower edge, which changes its size.
  elements.forEach((element, index) => {
    if (arranged) element.dataset.side = "above";
    else if (element.dataset.side === "above") element.dataset.side = "right";
    pins[index].forEach(pin => { pin.style.order = arranged ? String(pinOrder(anchors.get(pin.dataset.pin!))) : ""; });
  });
  const boxes = measureParts(elements, pins);
  const panel = arrangedLayout(boxes);
  const { scene, parts: placed } =
    alone ? (panel && readable(panel.scene, alone) ? panel : compactLayout(boxes))
    : panel ? arrangedAbove(board, panel, anchors, boxes)
    : wiredLayout(board, anchors, boxes);
  const wires = document.createDocumentFragment();
  const ends: { from: Anchor; to: Point; pin: HTMLElement; path?: string; colour: string }[] = [];
  let lane = 0;
  elements.forEach((element, index) => {
    const { x, y, side } = placed[index];
    const { width, height } = boxes[index];
    element.dataset.side = side;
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
        ends.push({ ...common, to, path: wirePath(from, to, side, scene.board.y + board.height / 2, from.side === side ? 0 : lane++) });
      }
    });
  });
  const above = panel ? wiresAbove(ends, { ...scene.board, ...board }) : [];
  ends.forEach(({ pin, path = "", colour }, index) => {
    for (const name of ["casing", "wire"]) {
      const line = document.createElementNS("http://www.w3.org/2000/svg", "path");
      line.setAttribute("class", name);
      line.setAttribute("d", path || above[index]);
      if (name === "wire") {
        line.setAttribute("stroke", colour);
        line.setAttribute("data-linked", pin.dataset.linked!);
      }
      wires.append(line);
    }
  });
  parts.querySelector(".part-wires")!.replaceChildren(wires);
  return scene;
}

/** Wires cross least when the lowest pin on the left side and the highest on the right come first. */
function pinOrder(end: Anchor | undefined) {
  return Math.round(end ? (end.side === "left" ? -end.y : end.y) : 0);
}

function readable(scene: Size, surface: Size) {
  return fitInto(scene, surface.width, surface.height) >= 0.75;
}
