import { expect, it } from "vitest";
import { pinLabel } from "./pinLabel";
it("maps board labels to MCU pins", () => {
  expect(pinLabel("arduino-uno", 17)).toBe("D2");
  expect(pinLabel("arduino-uno", 5)).toBe("D13");
  expect(pinLabel("arduino-uno", 8)).toBe("A0");
  expect(pinLabel("pico", 3)).toBe("GP3");
  expect(pinLabel("xiao-rp2040", 26)).toBe("D0/A0");
  expect(pinLabel("xiao-rp2350", 5)).toBe("D3");
  expect(pinLabel("nucleo-f411re", 5)).toBe("D13");
  expect(pinLabel("nucleo-f411re", 25)).toBe("D14");
  expect(pinLabel("nucleo-f411re", 33)).toBe("A4");
  expect(pinLabel("nucleo-f411re", 45)).toBe("PC13");
  expect(pinLabel("nucleo-f411re", 23)).toBe("PB7");
});
