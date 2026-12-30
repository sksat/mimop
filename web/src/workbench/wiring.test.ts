import { expect, it } from "vitest";
import { compactLayout, wiredLayout, wirePath, type Anchor, type PartBox } from "./wiring";

const board = { width: 400, height: 600 };
const anchors = new Map<string, Anchor>([
  ["GP2", { side: "left", x: -200, y: -200 }],
  ["GP7", { side: "left", x: -200, y: 0 }],
  ["GP18", { side: "right", x: 200, y: 100 }],
]);
const box = (pin: string, control = true, width = 180): PartBox => ({ width, height: 160, control, pins: [{ pin, y: 0 }] });

it("puts parts on the side of their pins, in pin order and clear of the board", () => {
  const { scene, parts } = wiredLayout(board, anchors, [box("GP7"), box("GP18", false, 280), box("GP2")]);
  expect(parts.map(part => part.side)).toEqual(["left", "right", "left"]);
  expect(parts[2].y + 80).toBeLessThan(parts[0].y - 80);
  expect(parts[0].x + 90).toBeLessThan(scene.board.x - 200);
  expect(parts[1].x - 140).toBeGreaterThan(scene.board.x + 200);
  expect(parts[0].x - 90).toBe(-scene.width / 2);
  expect(parts[1].x + 140).toBe(scene.width / 2);
});

it("keeps the board centred when there are no parts", () => {
  expect(wiredLayout(board, anchors, []).scene).toMatchObject({ ...board, board: { x: 0, y: 0 } });
});

it("stacks devices above one row of controls when compact", () => {
  const { scene, parts } = compactLayout([box("GP2"), box("GP18", false, 280), box("GP7")]);
  expect(parts[1].y).toBeLessThan(parts[0].y);
  expect(parts[0].y).toBe(parts[2].y);
  expect(parts[0].x + 90).toBeLessThan(parts[2].x - 90);
  expect(scene.width).toBe(388);
});

it("leads wires to another edge below the board", () => {
  expect(wirePath(anchors.get("GP2")!, { x: -300, y: 0 }, "left", 300, 0)).toMatch(/^M-200 -200C/);
  expect(wirePath(anchors.get("GP2")!, { x: 300, y: 0 }, "right", 300, 1)).toContain("V319");
});
