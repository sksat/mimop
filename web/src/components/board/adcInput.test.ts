import { expect, it } from "vitest";
import { adcChannels, adcChannelGpio, adcChannelLabel, adcFullScaleMillivolts, analogByPin, formatMillivolts, nextAnalogCommit } from "./adcInput";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

it("maps capability bits and board pins to channel labels", () => {
  expect(adcChannels({ ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0b1011 })).toEqual([0, 1, 3]);
  expect(adcChannelGpio("pico", 3)).toBe(29);
  expect(adcChannelLabel("pico", 0)).toBe("ADC0 (GP26)");
  expect(adcChannelLabel("pico", 3)).toBe("ADC3 (VSYS/3)");
  expect(adcChannelLabel("pico2", 3)).toBe("ADC3 (VSYS/3)");
  expect(adcChannelLabel("xiao-rp2350", 0)).toBe("A0 (D0)");
  expect(adcChannelLabel("xiao-rp2040", 0)).toBe("A0 (D0)");
  expect(adcChannelLabel("arduino-uno", 5)).toBe("A5");
  expect(adcChannelGpio("arduino-uno", 5)).toBe(13);
  expect(adcChannelLabel("arduino-nano", 7)).toBe("A7");
  expect(adcChannelGpio("arduino-nano", 7)).toBe(24);
  expect(adcFullScaleMillivolts("pico")).toBe(3300);
  expect(adcFullScaleMillivolts("arduino-uno")).toBe(5000);
  expect(formatMillivolts(1650)).toBe("1.650 V");
});

it("clamps committed integer millivolts and skips an unchanged value", () => {
  expect(nextAnalogCommit("5000", 1650, 3300)).toBe(3300);
  expect(nextAnalogCommit("1500.8", undefined, 3300)).toBe(1501);
  expect(nextAnalogCommit("1650", 1650, 3300)).toBeUndefined();
  expect(nextAnalogCommit("", undefined, 3300)).toBeUndefined();
});

it("maps only supported applied ADC channels to drawing pins", () => {
  const analog = new Map([[0, 750], [3, 1650], [5, 2500]]);
  expect([...analogByPin("pico", { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0b1001 }, analog)])
    .toEqual([[26, 750], [29, 1650]]);
  expect([...analogByPin("xiao-rp2350", { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0b111 }, analog)])
    .toEqual([[26, 750]]);
  expect([...analogByPin("arduino-uno", { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0b100001 }, analog)])
    .toEqual([[8, 750], [13, 2500]]);
  expect(analogByPin("pico", undefined, analog).size).toBe(0);
});

it("maps every Nucleo ADC1 channel to its MCU pin and header-first label", () => {
  const pins = [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 32, 33, 34, 35, 36, 37];
  const labels = [
    "A0 (PA0)", "A1 (PA1)", "ADC1_IN2 (PA2)", "ADC1_IN3 (PA3)",
    "A2 (PA4)", "ADC1_IN5 (PA5)", "ADC1_IN6 (PA6)", "ADC1_IN7 (PA7)",
    "A3 (PB0)", "ADC1_IN9 (PB1)", "A5 (PC0)", "A4 (PC1)",
    "ADC1_IN12 (PC2)", "ADC1_IN13 (PC3)", "ADC1_IN14 (PC4)", "ADC1_IN15 (PC5)",
  ];
  expect(adcChannels({ ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0xffff })).toEqual(pins.map((_, channel) => channel));
  pins.forEach((pin, channel) => {
    expect(adcChannelGpio("nucleo-f411re", channel)).toBe(pin);
    expect(adcChannelLabel("nucleo-f411re", channel)).toBe(labels[channel]);
  });
  expect(adcChannelGpio("nucleo-f411re", 16)).toBeUndefined();
  expect(adcFullScaleMillivolts("nucleo-f411re")).toBe(3300);
  expect([...analogByPin("nucleo-f411re", { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0xffff }, new Map([[0, 1000], [4, 1200], [8, 1800], [10, 2500], [11, 3300], [15, 500]]))])
    .toEqual([[0, 1000], [4, 1200], [16, 1800], [32, 2500], [33, 3300], [37, 500]]);
});

it("uses board-specific ADC1 labels for header and other pins", () => {
  expect(adcChannelLabel("nucleo-l476rg", 5)).toBe("A0 (PA0)");
  expect(adcChannelLabel("nucleo-l476rg", 1)).toBe("A5 (PC0)");
  expect(adcChannelLabel("nucleo-f446re", 11)).toBe("A4 (PC1)");
  expect(adcChannelLabel("nucleo-g071rb", 15)).toBe("A4 (PB11)");
  expect(adcChannelLabel("nucleo-g071rb", 17)).toBe("ADC1_IN17 (PC4)");
  expect(adcChannelGpio("nucleo-g071rb", 14)).toBeUndefined();
});

it("maps Blue Pill ADC1 channels across the A/B boundary", () => {
  expect(Array.from({ length: 11 }, (_, i) => adcChannelGpio("blue-pill", i)))
    .toEqual([0, 1, 2, 3, 4, 5, 6, 7, 16, 17, undefined]);
  expect(adcFullScaleMillivolts("blue-pill")).toBe(3300);
});

it.each(["nucleo-h743zi2", "nucleo-h753zi"] as const)("maps all MB1364 analog pads on %s", board => {
  const channels = adcChannels({ ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0xffcffffc });
  const pins = channels.map(ch => adcChannelGpio(board, ch));
  expect(pins).toEqual([91, 6, 36, 17, 92, 7, 37, 16, 32, 33, 34, 35, 2, 3, 0, 1, 4, 5, 89, 87, 85, 83, 90, 88, 86, 84, 93, 94]);
  for (const ch of [0, 1, 20, 21, 32]) expect(adcChannelGpio(board, ch)).toBeUndefined();
  expect([15, 10, 13, 5, 12, 26].map(ch => adcChannelLabel(board, ch))).toEqual([
    "A0 (PA3)", "A1 (PC0)", "A2 (PC3)", "A3 (PB1)", "A4 (PC2)", "A5 (PF10)",
  ]);
  expect(adcChannelLabel(board, 2)).toBe("ADC1_INP2 (PF11)");
  expect(adcChannelLabel(board, 22)).toBe("ADC3_INP2 (PF9)");
  expect(adcChannelLabel(board, 30)).toBe("ADC2_INP2 (PF13)");
  expect(adcChannelLabel(board, 31)).toBe("ADC2_INP6 (PF14)");
});

it("routes nRF52840 AIN channels to the same pads on both boards", () => {
  for (const board of ["nrf52840-dk", "nrf52840-dongle", "xiao-nrf52840"] as const) {
    const channels = adcChannels({ ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0xff });
    expect(channels.map(channel => adcChannelGpio(board, channel))).toEqual([2, 3, 4, 5, 28, 29, 30, 31]);
    expect(adcChannelLabel(board, 0)).toBe("AIN0 (P0.02)");
    expect(adcChannelGpio(board, 8)).toBeUndefined();
  }
});
