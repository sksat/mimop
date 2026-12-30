import { expect, it } from "vitest";
import { toBoard, toSurface, zoomAt, constrain } from "./boardView";

const view = { x: 30, y: -18, scale: 1.5 };
const point = { x: 90, y: 42 };

it("round trips drawing coordinates and keeps the zoom anchor still", () => {
  expect(toBoard(view, point)).toEqual({ x: 40, y: 40 });
  expect(toSurface(view, toBoard(view, point))).toEqual(point);
  for (const [factor, scale] of [[10, 4], [0.1, 0.5], [2, 3]]) {
    const next = zoomAt(view, point, factor);
    expect(next.scale).toBe(scale);
    expect(toBoard(next, point)).toEqual(toBoard(view, point));
  }
});

it("leaves a visible strip on both axes even after a long drag", () => {
  expect(constrain({ x: -1000, y: 1000, scale: 2 }, 400, 300, 100, 200))
    .toEqual({ x: -268, y: 318, scale: 2 });
});
