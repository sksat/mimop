import { expect, it } from "vitest";
import { rail, wireTarget } from "./headerSignal";

it("names the supplies alike on all boards", () => {
  expect(["GND", "3V3", "VDD", "5V"].map(rail)).toEqual(["GND", "3V3", "3V3", "5V"]);
  expect(["AGND", "AVDD", "3V3_EN", "E5V", "NC", "GP2"].map(rail)).toEqual(Array(6).fill(undefined));
});

it("leads a wire to a connected pin or to a supply", () => {
  const pins = new Map([["GP2", { signal: "PIN", pin: "GP2", linked: true }]]);
  expect(wireTarget(pins, "GP2", 2)).toBe("GP2");
  expect(wireTarget(pins, "GP3", 3)).toBeUndefined();
  expect(wireTarget(pins, "GND")).toBe("GND");
});
