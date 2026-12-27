import { describe, expect, it } from "vitest";
import { canDriveGpio, parseInputCapabilities } from "./types";

describe("input capabilities", () => {
  it("uses empty capabilities for bad JSON and invalid fields", () => {
    expect(parseInputCapabilities("not JSON")).toEqual({ gpioDriveLo: 0, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: false });
    expect(parseInputCapabilities('{"gpioDriveLo":-1,"buttons":["key",7],"reset":"yes"}')).toMatchObject({ gpioDriveLo: 0, buttons: ["key"], reset: false });
  });
  it("checks both GPIO mask words without bit shift wrapping", () => {
    const caps = parseInputCapabilities('{"gpioDriveLo":2147483648,"gpioDriveHi":1,"buttons":[],"adcChannels":0,"uartPorts":1,"reset":true}');
    expect(canDriveGpio(caps, 31)).toBe(true);
    expect(canDriveGpio(caps, 32)).toBe(true);
    expect(canDriveGpio(caps, 63)).toBe(false);
    expect(canDriveGpio(caps, 64)).toBe(false);
    expect(canDriveGpio(caps, 0.5)).toBe(false);
  });
});

it("requires explicit Ethernet support", () => {
  expect(parseInputCapabilities('{"ethernet":true}').ethernet).toBe(true);
  expect(parseInputCapabilities('{"ethernet":1}').ethernet).toBe(false);
});
