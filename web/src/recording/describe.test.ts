import { expect, it } from "vitest";
import { describeAction } from "./describe";

it("describes recorded actions with board pin labels", () => {
  expect(describeAction({ kind: "gpio", pin: 3, level: "high" }, "pico")).toBe("GP3 high");
  expect(describeAction({ kind: "gpio", pin: 31, level: "release" }, "pico")).toBe("GPIO31 release");
  expect(describeAction({ kind: "adc", channel: 0, millivolts: 1650 }, "pico")).toBe("ADC0 (GP26) 1.650 V");
  expect(describeAction({ kind: "adc", channel: 11, millivolts: 1650 }, "nucleo-f411re")).toBe("A4 (PC1) 1.650 V");
  expect(describeAction({ kind: "adc", channel: 5, millivolts: 1650 }, "nucleo-l476rg")).toBe("A0 (PA0) 1.650 V");
  expect(describeAction({ kind: "adc", channel: 15, millivolts: 1650 }, "nucleo-g071rb")).toBe("A4 (PB11) 1.650 V");
  expect(describeAction({ kind: "adc", channel: 9, millivolts: 500 }, "blue-pill")).toBe("ADC1_IN9 (PB1) 0.500 V");
  expect(describeAction({ kind: "adc", channel: 31, millivolts: 500 }, "nucleo-h753zi")).toBe("ADC2_INP6 (PF14) 0.500 V");
  expect(describeAction({ kind: "gpio", pin: 45, level: "low" }, "blue-pill")).toBe("C13 low");
  expect(describeAction({ kind: "gpio", pin: 21, level: "low" }, "nucleo-h743zi2")).toBe("D11 low");
  expect(describeAction({ kind: "reset" }, "pico")).toBe("RESET");
  expect(describeAction({ kind: "button", name: "USER", pressed: true }, "pico")).toBe("button USER pressed");
  expect(describeAction({ kind: "uart", port: 1, bytes: [65, 10] }, "pico")).toBe('UART1 "A\\n"');
});

it("describes the cable", () => {
  expect(describeAction({ kind: "ethernet", plugged: true }, "nucleo-h743zi2")).toBe("Ethernet cable plugged in");
  expect(describeAction({ kind: "ethernet", plugged: false }, "nucleo-h743zi2")).toBe("Ethernet cable unplugged");
});
