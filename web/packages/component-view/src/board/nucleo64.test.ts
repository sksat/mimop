import { expect, it } from "vitest";
import { NUCLEO64_PROFILES, nucleo64Headers, nucleo64Profile } from "./nucleo64";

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
    ["NC", undefined], ["IOREF", undefined], ["NRST", undefined], ["3V3", undefined],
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

it("shares the MB1136 wiring and F4 ADC and pad maps with the F446RE", () => {
  const f446 = NUCLEO64_PROFILES["nucleo-f446re"];
  expect(f446).toMatchObject({
    boardName: "ST Nucleo-F446RE", silkscreen: "NUCLEO-F446RE", mcuName: "STM32F446RE",
    coreName: "Cortex-M4F", ledLabel: "LD2", buttonGpio: 45,
    adcChannelGpio: f411.adcChannelGpio, arduinoAdcChannels: f411.arduinoAdcChannels,
  });
  expect(f446.pins).toBe(f411.pins);
  for (let pin = 0; pin < 64; pin++) expect(f446.bonded(pin)).toBe(f411.bonded(pin));
});

const g071 = NUCLEO64_PROFILES["nucleo-g071rb"];

it("matches the UM2324 connectors in drawing order", () => {
  expect(g071).toMatchObject({
    boardName: "ST Nucleo-G071RB", silkscreen: "NUCLEO-G071RB", mcuName: "STM32G071RB",
    coreName: "Cortex-M0+", ledLabel: "LD4", buttonGpio: 45,
  });
  const { leftPins, rightPins } = g071.pins;
  expect(leftPins.slice(0, 8)).toEqual(f411.pins.leftPins.slice(0, 8));
  expect(leftPins.slice(8).map(({ label, gpio }) => [label, gpio])).toEqual([
    ["A0", 0], ["A1", 1], ["A2", 4], ["A3", 17], ["A4", 27], ["A5", 28],
  ]);
  expect(rightPins.map(({ label, gpio }) => [label, gpio])).toEqual([
    ["D15", 24], ["D14", 25], ["AVDD", undefined], ["GND", undefined],
    ["D13", 5], ["D12", 6], ["D11", 7], ["D10", 16], ["D9", 39], ["D8", 9],
    ["D7", 8], ["D6", 30], ["D5", 20], ["D4", 21], ["D3", 19], ["D2", 10],
    ["D1", 36], ["D0", 37],
  ]);
  for (const side of ["leftPins", "rightPins"] as const) {
    expect(g071.pins[side].map(({ pin }) => pin)).toEqual(f411.pins[side].map(({ pin }) => pin));
  }
});

it("excludes internal G071 channels and unbonded port D pads", () => {
  expect(g071.adcChannelGpio).toEqual([
    0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 26, undefined, undefined, undefined, 27, 28, 36, 37,
  ]);
  expect(g071.arduinoAdcChannels).toEqual([0, 1, 4, 9, 15, 16]);
  const pins = Array.from({ length: 64 }, (_, pin) => pin);
  expect(pins.filter((pin) => !g071.bonded(pin))).toEqual([55, 58, 59, 60, 61, 62, 63]);
  for (const pin of [-1, 0.5, 64, NaN]) expect(g071.bonded(pin)).toBe(false);
});

it.each(Object.values(NUCLEO64_PROFILES))("gives $silkscreen the morpho pins of its manual, with the Arduino names", (profile) => {
  const { CN7, CN10 } = nucleo64Headers(profile);
  for (const [connector, plain] of [[CN7, profile.morpho.CN7], [CN10, profile.morpho.CN10]] as const) {
    expect(connector.map((p) => p.pin)).toEqual(Array.from({ length: 38 }, (_, i) => i + 1));
    expect(connector.map((p) => p.gpio)).toEqual(plain.map((p) => p.gpio));
  }
  const pads = [...CN7, ...CN10].flatMap((p) => p.gpio ?? []);
  expect(new Set(pads).size).toBe(pads.length);
  expect(pads.every((pin) => profile.bonded(pin))).toBe(true);
  // Both boards bring every Arduino signal out here too.
  const arduino = [...profile.pins.leftPins, ...profile.pins.rightPins].filter((p) => p.gpio !== undefined);
  const byGpio = new Map([...CN7, ...CN10].map((p) => [p.gpio, p.label]));
  expect(arduino.map((p) => byGpio.get(p.gpio))).toEqual(arduino.map((p) => p.label));
});

it("places the pins that differ between the boards", () => {
  const pads = (board: keyof typeof NUCLEO64_PROFILES, connector: "CN7" | "CN10", pins: number[]) =>
    pins.map((pin) => NUCLEO64_PROFILES[board].morpho[connector][pin - 1].label);
  expect(pads("nucleo-f411re", "CN10", [11, 17, 18, 25, 28, 35, 37])).toEqual(["PA5", "PB6", "NC", "PB10", "PB14", "PA2", "PA3"]);
  expect(pads("nucleo-l476rg", "CN10", [18])).toEqual(["PB11"]);
  expect(pads("nucleo-g071rb", "CN10", [6, 11, 17, 18, 25, 28, 35, 37])).toEqual(["PA3", "PA5", "PB0", "PC0", "PB14", "PB10", "PC4", "PC5"]);
  expect(pads("nucleo-f411re", "CN7", [9, 29, 34, 36, 38])).toEqual(["NC", "PH0", "PB0", "PC1", "PC0"]);
  expect(pads("nucleo-g071rb", "CN7", [9, 29, 34, 36, 38])).toEqual(["PD0", "PF0", "PB1", "PB11", "PB12"]);
});
