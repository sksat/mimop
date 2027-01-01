import { describe, expect, it } from "vitest";
import { arrangedAbove, arrangedLayout, facingSide, nearestRail, wiredLayout, wirePath, wiresAbove, type Anchor, type ComponentBox } from "./wiring";

const board = { width: 400, height: 600 };
const anchors = new Map<string, Anchor>([
  ["GP2", { side: "left", x: -200, y: -200 }],
  ["GP7", { side: "left", x: -200, y: 0 }],
  ["GP18", { side: "right", x: 200, y: 100 }],
]);
const box = (pin: string, width = 180): ComponentBox => ({ width, height: 160, pins: [{ pin, y: 0 }] });

it("puts components on the side of their pins, in pin order and clear of the board", () => {
  const { scene, components } = wiredLayout(board, anchors, [box("GP7"), box("GP18", 280), box("GP2")]);
  expect(components.map(component => component.side)).toEqual(["left", "right", "left"]);
  expect(components[2].y + 80).toBeLessThan(components[0].y - 80);
  expect(components[0].x + 90).toBeLessThan(scene.board.x - 200);
  expect(components[1].x - 140).toBeGreaterThan(scene.board.x + 200);
  expect(components[0].x - 90).toBe(-scene.width / 2);
  expect(components[1].x + 140).toBe(scene.width / 2);
});

it("puts a component level with its pins, as far as the board reaches", () => {
  expect(wiredLayout(board, anchors, [box("GP2")]).components[0].y).toBe(-200);
  const corner = new Map<string, Anchor>([["GP0", { side: "left", x: -200, y: -290 }]]);
  expect(wiredLayout(board, corner, [box("GP0")]).components[0].y).toBe(-220);
});

it("uses the supply pin with the shortest wires", () => {
  const rails: Anchor[] = [{ side: "right", x: 200, y: -200 }, { side: "left", x: -200, y: -150 }, { side: "left", x: -200, y: 100 }];
  expect(nearestRail(rails, [anchors.get("GP2")!])).toBe(rails[1]);
  expect(nearestRail(rails, [anchors.get("GP18")!])).toBe(rails[0]);
  expect(nearestRail(rails, [])).toBeUndefined();
  expect(nearestRail([], [anchors.get("GP2")!])).toBeUndefined();
});

it("keeps the board centred when there are no components", () => {
  expect(wiredLayout(board, anchors, []).scene).toMatchObject({ ...board, board: { x: 0, y: 0 } });
});

it("leads wires to another edge below the board", () => {
  const at = { x: 0, y: 0, ...board };
  expect(wirePath(anchors.get("GP2")!, { x: -300, y: 0 }, "left", at, 0, 1)).toMatch(/^M-200 -200C/);
  expect(wirePath(anchors.get("GP2")!, { x: 300, y: 0 }, "right", at, 1, 2)).toMatch(/V341H279V0H300$/);
  // A component close to the board does not draw the wires over its pin names.
  expect(wirePath(anchors.get("GP2")!, { x: 210, y: 0 }, "right", at, 1, 2)).toMatch(/V341H208V0H210$/);
});

it("turns the pins of a component toward the board", () => {
  const at = { x: 10, y: 0, ...board };
  expect(facingSide({ x: 0, y: -400 }, at)).toBe("above");
  expect(facingSide({ x: 0, y: 400 }, at)).toBe("left");
  expect(facingSide({ x: 300, y: -300 }, at)).toBe("right");
});

describe("components that the project arranges", () => {
  const at = (pin: string, x: number, y = 0): ComponentBox => ({ ...box(pin), at: { x, y }, pins: [{ pin, x: 0, y: 80 }] });
  const boxes = [at("GP18", 0, -20), at("GP2", -250), at("GP7", 250)];

  it("keeps the arrangement around its own centre", () => {
    const panel = arrangedLayout(boxes)!;
    expect(panel.components.map(({ x, y }) => [x, y])).toEqual([[0, -10], [-250, 10], [250, 10]]);
    expect(panel.scene).toMatchObject({ width: 680, height: 180 });
  });

  it("falls back to an automatic layout when a component was added to the project", () => {
    expect(arrangedLayout([...boxes, box("GP7")])).toBeUndefined();
    expect(arrangedLayout([])).toBeUndefined();
  });

  it("puts the arrangement above the board and leads every wire around the board", () => {
    const { scene, components } = arrangedAbove(board, arrangedLayout(boxes)!, anchors, boxes);
    const top = scene.board.y - board.height / 2, bottom = scene.board.y + board.height / 2;
    expect(Math.max(...components.map(({ y }) => y + 80))).toBeLessThan(top);
    expect(bottom).toBeLessThanOrEqual(scene.height / 2);
    const wires = boxes.map(({ pins }, i) => {
      const end = anchors.get(pins[0].pin)!;
      return { from: { ...end, y: scene.board.y + end.y }, to: { x: components[i].x, y: components[i].y + 80 } };
    });
    for (const path of wiresAbove(wires, { ...scene.board, ...board })) {
      const numbers = path.match(/-?[\d.]+/g)!.map(Number);
      const points = numbers.flatMap((x, i) => i % 2 ? [] : [[x, numbers[i + 1]]]);
      expect(points.every(([x, y]) => Math.abs(x) <= scene.width / 2 && Math.abs(y) <= scene.height / 2)).toBe(true);
      expect(points.every(([x, y]) => Math.abs(x) >= 200 || y <= top || y >= bottom)).toBe(true);
    }
  });
});
