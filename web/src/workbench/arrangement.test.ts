import { expect, it } from "vitest";
import { Arrangement } from "./arrangement";

it("shares arranged centres and keeps automatic moves per view", () => {
  const a = new Arrangement({ at: { A: { x: 0, y: 1 } } });
  a.move("A", true, { x: 2, y: 3 });
  a.move("B", true, { x: 1, y: 4 });
  expect(a.all.get("A")).toEqual(a.compact.get("A"));
  expect(a.all.has("B")).toBe(false);
  const b = new Arrangement(a.save());
  expect(b.compact.get("B")).toEqual({ x: 1, y: 4 });
  b.reset();
  expect(b.all.size + b.compact.size).toBe(0);
  expect(b.at.A.y).toBe(1);
});

it("exports the visible compact positions for a moved automatic layout", () => {
  const a = new Arrangement();
  a.centres = { board: { x: 0, y: 0 }, A: { x: 200, y: 0 } };
  a.move("A", true, { x: 5, y: 6 });
  a.compactCentres = { A: { x: 5, y: 6 } };
  expect(a.exportPositions().A).toEqual({ x: 5, y: 6 });
});

it("notifies on moves and treats an inverse move as unchanged",()=>{
  const a = new Arrangement();
  let calls = 0;
  const stop = a.subscribe(()=>calls++);
  const initial = a.moves();
  a.move("board", false, {x:4,y:0});
  expect(a.moves()).not.toBe(initial);
  a.move("board", false, {x:-4,y:0});
  expect(a.moves()).toBe(initial);
  stop();
  expect(calls).toBe(2);
});
