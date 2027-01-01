import { expect, it } from "vitest";
import { outline } from "@sksat/mimop-component-view";
it("keeps sparse GPIO indices and port groups", () => {
  const view = outline("Panel", [0,16].map((gpio,i)=>({name:["PA0","PB0"][i],gpio,port:["PA","PB"][i],aliases:[],kind:"gpio" as const})),1,["B1"]);
  expect(view.pins.map(p=>p.gpio)).toEqual([0,16]);
  expect(view.pins[0].at.x).not.toBe(view.pins[1].at.x);
  expect(view.buttons[0].name).toBe("B1");
});
