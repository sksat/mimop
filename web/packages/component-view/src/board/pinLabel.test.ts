import { expect, it } from "vitest";
import { pinLabel } from "./pinLabel";
it("maps board labels to MCU pins", () => {
  expect(pinLabel("arduino-uno", 17)).toBe("D2");
  expect(pinLabel("arduino-uno", 5)).toBe("D13");
  expect(pinLabel("arduino-uno", 8)).toBe("A0");
  expect(pinLabel("arduino-nano", 8)).toBe("A0");
  expect(pinLabel("arduino-nano", 23)).toBe("A6");
  expect(pinLabel("pico", 3)).toBe("GP3");
  expect(pinLabel("xiao-rp2040", 26)).toBe("D0/A0");
  expect(pinLabel("xiao-rp2350", 5)).toBe("D3");
  expect(pinLabel("nucleo-f411re", 5)).toBe("D13");
  expect(pinLabel("nucleo-f411re", 25)).toBe("D14");
  expect(pinLabel("nucleo-f411re", 33)).toBe("A4");
  expect(pinLabel("nucleo-f411re", 45)).toBe("B1");
  expect(pinLabel("nucleo-f411re", 23)).toBe("PB7");
});

it("excludes unbonded Nucleo pins and keeps VCP pins distinct from CN9", () => {
  expect(pinLabel("nucleo-f411re", 2)).toBe("PA2");
  expect(pinLabel("nucleo-f411re", 3)).toBe("PA3");
  expect(pinLabel("nucleo-f411re", 59)).toBeUndefined();
  expect(pinLabel("nucleo-f411re", 27)).toBeUndefined();
  expect(pinLabel("nucleo-f411re", 50)).toBe("PD2");
});

it("distinguishes G071 LPUART1 header pins from the USART2 VCP", () => {
  expect(pinLabel("nucleo-f446re", 37)).toBe("PC5");
  expect(pinLabel("nucleo-f446re", 45)).toBe("B1");
  expect([37, 36, 2, 3, 45, 55, 57].map((pin) => pinLabel("nucleo-g071rb", pin)))
    .toEqual(["D0", "D1", "PA2", "PA3", "B1", undefined, "PD9"]);
});

it("uses Blue Pill header names and physical names for internal pads", () => {
  expect([2, 3, 9, 13, 14, 18, 26, 27, 32, 45, 48, 49].map(pin => pinLabel("blue-pill", pin)))
    .toEqual(["A2", "A3", "A9", "PA13", "PA14", "PB2", "B10", "B11", undefined, "C13", "PD0 (OSC_IN)", "PD1 (OSC_OUT)"]);
});
