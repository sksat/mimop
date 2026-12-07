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

it("has no Nucleo ADC inputs and uses the 3.3 V board scale", () => {
  expect(adcChannels({ ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0 })).toEqual([]);
  expect(adcChannelGpio("nucleo-f411re", 0)).toBeUndefined();
  expect(adcFullScaleMillivolts("nucleo-f411re")).toBe(3300);
  expect(analogByPin("nucleo-f411re", EMPTY_INPUT_CAPABILITIES, new Map([[0, 1000]])).size).toBe(0);
});
