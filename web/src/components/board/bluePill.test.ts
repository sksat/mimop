import { expect, it } from "vitest";
import { BLUE_PILL } from "./bluePill";

it("matches the component-side headers from USB to SWD", () => {
  const { leftPins, rightPins, bottomPins } = BLUE_PILL.pins;
  expect(leftPins.map(p => p.label).join(" ")).toBe("B12 B13 B14 B15 A8 A9/TX1 A10/RX1 A11 A12 A15 B3 B4 B5 B6 B7 B8 B9 5V G 3V3");
  expect(rightPins.map(p => p.label).join(" ")).toBe("G G 3V3 R B11/RX3 B10/TX3 B1 B0 A7 A6 A5 A4 A3/RX2 A2/TX2 A1 A0 C15 C14 C13 VB");
  expect(bottomPins.map(p => p.label)).toEqual(["3V3", "IO", "CLK", "G"]);
  expect(bottomPins.map(p => p.gpio)).toEqual([undefined, 13, 14, undefined]);
  for (const { label, gpio, color } of [...leftPins, ...rightPins]) {
    if (label.includes("/")) expect(color, label).toBe("uart");
    const pad = /^([ABC])(\d+)/.exec(label);
    expect(gpio, label).toBe(pad ? "ABC".indexOf(pad[1]) * 16 + Number(pad[2]) : undefined);
  }
});

it("limits drive pins to the 37 LQFP48 GPIOs", () => {
  const pins = Array.from({ length: 64 }, (_, i) => i);
  expect(pins.filter(BLUE_PILL.bonded)).toEqual([...pins.slice(0, 32), 45, 46, 47, 48, 49]);
});

it("matches the Blue Pill gpioDrive capability mask", () => {
  let mask = 0n;
  for (let gpio = 0; gpio < 64; gpio++) {
    if (BLUE_PILL.bonded(gpio)) mask |= 1n << BigInt(gpio);
  }
  // web/bindings/src/bridge.rs::input_capabilities_match_board_contracts pins the same mask from the board crate.
  expect(mask).toBe(0x0003_e000_ffff_ffffn);
});
