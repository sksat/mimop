import { expect, it } from "vitest";
import { networkPaths, type WireEnd } from "./networkWiring";

const box = (x: number) => ({ x, y: 0, width: 100, height: 200 });
const A = box(-100), B = box(100);
const end = (board: typeof A, side: WireEnd["side"], y: number): WireEnd =>
  ({ box: board, side, y, x: side === "bottom" ? board.x : board.x + (side === "left" ? -40 : 40) });
const numbers = (path: string) => path.match(/-?\d+(\.\d+)?/g)!.map(Number);
const xs = (path: string) => numbers(path).filter((_, i) => i % 2 === 0);
const ys = (path: string) => numbers(path).filter((_, i) => i % 2 === 1);

it("goes straight through the gap between pins that face each other", () => {
  const [path] = networkPaths([[end(A, "right", 20), end(B, "left", -20)]]);
  expect(Math.min(...ys(path))).toBe(-20);
  expect(Math.max(...ys(path))).toBe(20);
});

it("goes over a board whose pin faces away, and beside the other wires", () => {
  const paths = networkPaths([
    [end(A, "left", -30), end(B, "left", -10)],
    [end(B, "left", -30), end(A, "left", -10)],
  ]);
  for (const path of paths) expect(Math.min(...ys(path))).toBeLessThan(-100);
  expect(new Set(paths.map(path => Math.min(...ys(path)))).size).toBe(2);
  expect(new Set(paths.map(path => Math.min(...xs(path)))).size).toBe(2);
});

it("leads a cable below both boards", () => {
  const [path] = networkPaths([[end(A, "bottom", 95), end(B, "bottom", 95)]]);
  expect(Math.max(...ys(path))).toBeGreaterThan(100);
});
