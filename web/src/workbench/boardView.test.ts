import { expect, it } from "vitest";
import { toBoard, toSurface, zoomAt, constrain, fitDrawing, fitInto } from "./boardView";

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

it("keeps a manual scale in drawing units as responsive SVG sizes change", () => {
  const large = fitDrawing(800, 1.2, 472, 482, 13, 13.3);
  const small = fitDrawing(390, 0.8, 472, 482, 13, 13.3);
  expect(large.correction * 1.2).toBeCloseTo(small.correction * 0.8);
  expect(large.fit * large.width).toBeLessThan(800);
  expect(small.fit * small.correction * 0.8 * 13).toBeCloseTo(10);
  expect(small.fit).toBeLessThan(large.fit);
});

it("keeps the RJ45 on a short board surface", () => {
  const view = fitDrawing(390, 0.38, 584, 1190, 19.5, 18.4, true);
  expect(view.fit * view.height).toBeCloseTo(1190 * 0.38 * 1.08);
});

it("fits all of the content into the surface", () => {
  const scale = fitInto({ width: 800, height: 600 }, 584, 600);
  expect(scale * 800).toBeLessThanOrEqual(584);
  expect(scale * 600).toBeLessThanOrEqual(600);
});
