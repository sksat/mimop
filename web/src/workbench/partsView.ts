import type { Scene, Size } from "./boardView";
import { compactLayout, wiredLayout, wirePath, type Anchor, type PartBox, type Side } from "./wiring";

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

/** Places the parts around the board, draws their wires and returns the size of the whole scene. */
export function placeParts(art: HTMLElement, parts: HTMLElement, board: Size, compact: boolean): Scene {
  const elements = Array.from(parts.querySelectorAll<HTMLElement>(".part"));
  const anchors = boardAnchors(art, board);
  const pins = elements.map(element => Array.from(element.querySelectorAll<HTMLElement>("[data-pin]")));
  pins.flat().forEach(pin => pin.toggleAttribute("data-wired", !compact && anchors.has(pin.dataset.pin!)));
  const boxes = elements.map((element, index): PartBox => ({
    width: element.offsetWidth,
    height: element.offsetHeight,
    control: element.dataset.control !== undefined,
    pins: pins[index].map(pin => ({ pin: pin.dataset.pin!, y: pin.offsetTop + pin.offsetHeight / 2 - element.offsetHeight / 2 })),
  }));
  const { scene, parts: placed } = compact ? compactLayout(boxes) : wiredLayout(board, anchors, boxes);
  const wires = document.createDocumentFragment();
  let lane = 0;
  elements.forEach((element, index) => {
    const { x, y, side } = placed[index];
    const { width, height } = boxes[index];
    element.dataset.side = side;
    element.style.left = x - width / 2 + "px";
    element.style.top = y - height / 2 + "px";
    if (compact) return;
    boxes[index].pins.forEach((pin, i) => {
      const end = anchors.get(pin.pin);
      if (!end) return;
      const from = { side: end.side, x: scene.board.x + end.x, y: scene.board.y + end.y };
      const to = { x: x + (side === "left" ? width : -width) / 2, y: y + pin.y };
      const path = wirePath(from, to, side, scene.board.y + board.height / 2, from.side === side ? 0 : lane++);
      for (const name of ["casing", "wire"]) {
        const line = document.createElementNS("http://www.w3.org/2000/svg", "path");
        line.setAttribute("class", name);
        line.setAttribute("d", path);
        if (name === "wire") {
          line.setAttribute("stroke", COLORS[i % COLORS.length]);
          line.setAttribute("data-linked", pins[index][i].dataset.linked!);
        }
        wires.append(line);
      }
    });
  });
  parts.querySelector(".part-wires")!.replaceChildren(wires);
  return scene;
}
