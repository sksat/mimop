import { describe, expect, it, vi } from "vitest";
import type { KeyboardEvent } from "react";
import { nextDrive, pinAriaLabel, pinButtonProps, pinHandlers } from "./pinInput";

describe("pin input", () => {
  it("cycles acknowledged states", () => {
    expect(nextDrive(undefined)).toBe("high");
    expect(nextDrive("high")).toBe("low");
    expect(nextDrive("low")).toBe("release");
  });
  it("describes the next activation", () => {
    expect(pinAriaLabel("GP2", undefined)).toBe("GP2: released. Activate to drive high");
    expect(pinAriaLabel("GP2", "high")).toBe("GP2: driven high. Activate to drive low");
    expect(pinAriaLabel("GP2", "low")).toBe("GP2: driven low. Activate to release");
  });
  it("returns button props only for supported pins and guards disabled activation", () => {
    const onDrive = vi.fn();
    const input = {
      enabled: true,
      driven: new Map<number, "high" | "low">([[3, "high"]]),
      caps: { gpioDriveLo: 1 << 3, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true },
      onDrive,
    };
    expect(pinButtonProps(undefined, 3, "GP3")).toEqual({});
    expect(pinButtonProps(input, 4, "GP4")).toEqual({});
    const props = pinButtonProps(input, 3, "GP3");
    expect(props).toMatchObject({
      role: "button", tabIndex: 0, "aria-disabled": false,
      "aria-label": "GP3: driven high. Activate to drive low",
    });
    if (!("onClick" in props) || typeof props.onClick !== "function") throw new Error("missing pin handler");
    props.onClick();
    expect(onDrive).toHaveBeenCalledWith(3, "low");
    input.enabled = false;
    const disabled = pinButtonProps(input, 3, "GP3");
    expect(disabled).toMatchObject({ tabIndex: -1, "aria-disabled": true });
    if (!("onClick" in disabled) || typeof disabled.onClick !== "function") throw new Error("missing pin handler");
    disabled.onClick();
    expect(onDrive).toHaveBeenCalledTimes(1);
  });
  it("activates once per key press, not per auto-repeat", () => {
    const onDrive = vi.fn();
    const input = { enabled: true, driven: new Map<number, "high" | "low">(), onDrive };
    const { onKeyDown } = pinHandlers(input, 2);
    const key = (k: string, repeat: boolean) => {
      const preventDefault = vi.fn();
      onKeyDown({ key: k, repeat, preventDefault } as unknown as KeyboardEvent<SVGGElement>);
      return preventDefault;
    };
    expect(key(" ", false)).toHaveBeenCalled();
    expect(key(" ", true)).toHaveBeenCalled();
    key("Enter", true);
    key("a", false);
    expect(onDrive).toHaveBeenCalledTimes(1);
  });
  it("ignores a second click while a drive is pending", () => {
    const onDrive = vi.fn();
    const pending = new Map<number, "high" | "low" | "release">();
    const input = { enabled: true, driven: new Map<number, "high" | "low">(), pending, onDrive };
    const { onClick } = pinHandlers(input, 3);
    onClick();
    pending.set(3, "high");
    onClick();
    expect(onDrive).toHaveBeenCalledTimes(1);
  });
});
