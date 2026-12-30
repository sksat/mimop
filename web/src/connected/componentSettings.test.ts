import { expect, it } from "vitest";
import { componentPins, headerSignal, parseBusComponents } from "./busComponents";
import { addComponent } from "./specs";

const component = { index: 0, spec: "24c02@0x50,scl=PB8,sda=PB9", instance: "I2C1", routed: false, everRouted: false, selected: null };

it("keeps validated signal diagnostics", () => {
  const signal = { signal: "SCL", pin: "PB8", linked: false, reason: "needs AF4" };
  const parse = (signals: unknown) => parseBusComponents(JSON.stringify([{ ...component, signals }]));
  expect(parse([signal])[0].signals).toEqual([signal]);
  expect(() => parse([{ ...signal, linked: 1 }])).toThrow();
});

it("ignores equivalent components and rejects unshareable additions", () => {
  const list = [component.spec];
  expect(addComponent(list, "24C02@80,SDA=pb9,SCL=pb8")).toBe(list);
  expect(addComponent(list, "24c02,sda=PB9,scl=PB8")).toBe(list);
  expect(addComponent(list, "24c02@0x51,sda=PB9,scl=PB8")).toHaveLength(2);
  expect(addComponent(list, "x".repeat(129))).toBe(list);
  const full = Array<string>(8).fill(component.spec);
  expect(addComponent(full, "spi-echo")).toBe(full);
});

it("uses canonical specs for legacy status and CS without a mux signal", () => {
  const spec = "w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PB6";
  const pins = componentPins(["w25q16,sck=D13,mosi=D11,miso=D12,cs=D10"],
    [{ ...component, spec, instance: "SPI1", selected: false, routed: true, everRouted: true }]);
  expect(headerSignal(pins, "D10", 22)).toMatchObject({ signal: "CS", linked: true });
  expect(headerSignal(pins, "D13", 5)).toMatchObject({ signal: "SCK", linked: true });
});
