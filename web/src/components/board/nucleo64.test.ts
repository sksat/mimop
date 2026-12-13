import { expect, it } from "vitest";
import { NUCLEO64_PROFILES, nucleo64Profile } from "./nucleo64";

const f411 = NUCLEO64_PROFILES["nucleo-f411re"];

it("looks up only Nucleo-64 boards", () => {
  expect(nucleo64Profile("nucleo-f411re")).toBe(f411);
  expect(nucleo64Profile("pico")).toBeUndefined();
  expect(nucleo64Profile("arduino-uno")).toBeUndefined();
});

it("preserves F411RE drawing labels and B1 wiring", () => {
  expect(f411).toMatchObject({
    boardName: "ST Nucleo-F411RE",
    silkscreen: "NUCLEO-F411RE",
    mcuName: "STM32F411RE",
    coreName: "Cortex-M4F",
    ledLabel: "LD2",
    buttonGpio: 45,
  });
});

it("matches the stock UM1724 Arduino connectors in drawing order", () => {
  const { leftPins, rightPins } = f411.pins;
  expect(leftPins.map(({ label, gpio }) => [label, gpio])).toEqual([
    ["NC", undefined], ["IOREF", undefined], ["RESET", undefined], ["3V3", undefined],
    ["5V", undefined], ["GND", undefined], ["GND", undefined], ["VIN", undefined],
    ["A0", 0], ["A1", 1], ["A2", 4], ["A3", 16], ["A4", 33], ["A5", 32],
  ]);
  expect(rightPins.map(({ label, gpio }) => [label, gpio])).toEqual([
    ["D15", 24], ["D14", 25], ["AVDD", undefined], ["GND", undefined],
    ["D13", 5], ["D12", 6], ["D11", 7], ["D10", 22], ["D9", 39], ["D8", 9],
    ["D7", 8], ["D6", 26], ["D5", 20], ["D4", 21], ["D3", 19], ["D2", 10],
    ["D1 (NC)", undefined], ["D0 (NC)", undefined],
  ]);
});

it("maps F411RE ADC1 channels and preserves A0 through A5 order", () => {
  expect(f411.adcChannelGpio).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 32, 33, 34, 35, 36, 37]);
  expect(f411.arduinoAdcChannels).toEqual([0, 1, 4, 8, 11, 10]);
});

it("excludes PB11 and bonds only PD2 on port D per DS10314", () => {
  const pins = Array.from({ length: 64 }, (_, pin) => pin);
  expect(pins.slice(0, 48).filter((pin) => !f411.bonded(pin))).toEqual([27]);
  expect(pins.slice(48).filter(f411.bonded)).toEqual([50]);
  for (const pin of [-1, 0.5, 64, NaN]) expect(f411.bonded(pin)).toBe(false);
});
