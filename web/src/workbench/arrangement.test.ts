import { expect, it } from "vitest";
import { Arrangement } from "./arrangement";

it("saves moves apart from the centres of the project", () => {
  const a = new Arrangement({ at: { A: { x: 0, y: 1 } } });
  a.move("A", { x: 2, y: 3 });
  a.move("B", { x: 1, y: 4 });
  const b = new Arrangement(a.save());
  expect(Object.fromEntries(b.moves)).toEqual({ A: { x: 2, y: 3 }, B: { x: 1, y: 4 } });
  b.reset();
  expect(b.moves.size).toBe(0);
  expect(b.at.A.y).toBe(1);
});

it("exports the shown positions once the user moved something", () => {
  const a = new Arrangement({ at: { A: { x: 1, y: 1 } } });
  expect(a.exportPositions()).toEqual({ A: { x: 1, y: 1 } });
  a.move("A", { x: 5, y: 6 });
  a.centres = { board: { x: 0, y: 0 }, A: { x: 6, y: 7 } };
  expect(a.exportPositions()).toEqual(a.centres);
});

it("notifies on moves and treats an inverse move as unchanged",()=>{
  const a = new Arrangement();
  let calls = 0;
  const stop = a.subscribe(()=>calls++);
  const initial = a.snapshot();
  a.move("board", {x:4,y:0});
  expect(a.snapshot()).not.toBe(initial);
  a.move("board", {x:-4,y:0});
  expect(a.snapshot()).toBe(initial);
  stop();
  expect(calls).toBe(2);
});
