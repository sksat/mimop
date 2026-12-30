import { render } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { BoardRenderer, type BoardConfig } from "./Renderer";

/**
 * UI-8 nit (7): direct BoardRenderer tests for the bit-boundary edge
 * cases that no existing per-board fixture exercises. Today's boards
 * top out at GPIO 29 (Pico) so the `1 << 31` sign-flip and the
 * `outputHi` branch would otherwise ship untested.
 */

function makeConfig(overrides: Partial<BoardConfig> = {}): BoardConfig {
  return {
    svgRaw: "<svg viewBox='0 0 10 10'></svg>",
    ledLabel: "TEST",
    leftPins: [],
    rightPins: [],
    bottomPins: [],
    pinLayout: {
      viewBox: "0 0 400 400",
      startY: 20,
      spacing: 20,
      left: { x: 0, width: 60 },
      right: { x: 340, width: 60 },
      fontSize: 12,
      labelHeight: 16,
      showPinNumbers: false,
    },
    ...overrides,
  };
}

describe("BoardRenderer readPinState bit-boundary handling", () => {
  it("GPIO 31 lights up when outputLo bit 31 is set (u32 coerce guard)", () => {
    // `1 << 31` in JS is the signed sentinel -2147483648. If the mask
    // ever leaves the local bitwise-AND world (a stray positivity
    // check, JSON round-trip, etc.), the sign flip would silently
    // misclassify GPIO 31 as inactive. `>>> 0` in readPinState keeps
    // the bit pattern unsigned; this test pins that guarantee.
    const config = makeConfig({
      leftPins: [{ pin: 1, label: "GP31", color: "gpio", gpio: 31 }],
    });
    const bit31 = (1 << 31) >>> 0; // 0x8000_0000 as a positive Number
    const { container } = render(
      <BoardRenderer
        ledOn={false}
        config={config}
        gpio={{
          pinCount: 32,
          outputLo: bit31,
          outputEnableLo: bit31,
        }}
      />,
    );
    const gp31 = container.querySelector('[data-pin-label="GP31"]');
    expect(gp31).not.toBeNull();
    expect(gp31?.getAttribute("data-gpio-active")).toBe("true");
  });

  it("GPIO 32 lights up when outputHi bit 0 is set (hi-bank branch)", () => {
    // The upper-bank branch is only reachable on RP2350 (48 pins) and
    // has no per-board component yet. Cover it here so the >= 32
    // arithmetic (`gpioNum - 32`) doesn't silently regress.
    const config = makeConfig({
      leftPins: [{ pin: 1, label: "GP32", color: "gpio", gpio: 32 }],
    });
    const { container } = render(
      <BoardRenderer
        ledOn={false}
        config={config}
        gpio={{
          pinCount: 48,
          outputLo: 0,
          outputEnableLo: 0,
          outputHi: 1,
          outputEnableHi: 1,
        }}
      />,
    );
    const gp32 = container.querySelector('[data-pin-label="GP32"]');
    expect(gp32?.getAttribute("data-gpio-active")).toBe("true");
  });

  it("GPIO 32 stays inactive when outputHi is undefined (Pico/Uno lo-only shape)", () => {
    // pinCount <= 32 boards elide the hi-bank fields; a hypothetical
    // gpio=32 PinDef must not throw and must not light up (the `?? 0`
    // fallback in readPinState).
    const config = makeConfig({
      leftPins: [{ pin: 1, label: "GP32", color: "gpio", gpio: 32 }],
    });
    const { container } = render(
      <BoardRenderer
        ledOn={false}
        config={config}
        gpio={{
          pinCount: 48, // gpioNum < pinCount, so the OOB early-return does not fire
          outputLo: 0,
          outputEnableLo: 0,
          // outputHi / outputEnableHi absent
        }}
      />,
    );
    const gp32 = container.querySelector('[data-pin-label="GP32"]');
    expect(gp32?.getAttribute("data-gpio-active")).toBeNull();
  });

  it.each(["left", "right"] as const)("puts the %s pin number in its own box beside the pad", (side) => {
    const base = makeConfig();
    const pins = [{ pin: 7, label: "RUN", color: "sys" as const }];
    const config = makeConfig({
      leftPins: side === "left" ? pins : [],
      rightPins: side === "right" ? pins : [],
      pinLayout: { ...base.pinLayout, showPinNumbers: true },
    });
    const { container } = render(<BoardRenderer ledOn={false} config={config} />);
    const number = container.querySelector("[data-pin-number]")!;
    const span = (rect: Element) => {
      const x = Number(rect.getAttribute("x"));
      return [x, x + Number(rect.getAttribute("width"))] as const;
    };
    const name = span(container.querySelector('[data-pin-label="RUN"] > rect')!);
    const box = span(number.previousElementSibling!);
    expect(number.textContent).toBe("7");
    if (side === "left") expect(box[0]).toBeGreaterThan(name[1]);
    else expect(box[1]).toBeLessThan(name[0]);
  });
});

describe("BoardRenderer input", () => {
  it("opens an enabled pin by click and keyboard from acknowledged state", async () => {
    const { fireEvent } = await import("@testing-library/react");
    const { vi } = await import("vitest");
    const onOpen = vi.fn();
    const config = makeConfig({ resetLabel: "RUN (reset)", leftPins: [{ pin: 4, label: "GP2", color: "gpio", gpio: 2 }] });
    const input = { enabled: true, driven: new Map<number, "high" | "low">(), onOpen, onDrive: vi.fn(), caps: { gpioDriveLo: 4, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true }, onReset: vi.fn() };
    const { getByRole, rerender } = render(<BoardRenderer ledOn={false} config={config} input={input} />);
    const pin = getByRole("button", { name: "GP2: released. Open inputs" });
    expect(pin.querySelector("title")?.textContent).toContain("GP2: released");
    fireEvent.click(pin);
    expect(onOpen).toHaveBeenLastCalledWith(2, expect.any(String), expect.anything());
    input.driven = new Map([[2, "high"]]);
    rerender(<BoardRenderer ledOn={false} config={config} input={input} />);
    expect(pin.querySelector(".board-pin-badge")?.textContent).toBe("High");
    fireEvent.keyDown(pin, { key: "Enter" });
    expect(onOpen).toHaveBeenLastCalledWith(2, expect.any(String), expect.anything());
    input.driven = new Map([[2, "low"]]);
    rerender(<BoardRenderer ledOn={false} config={config} input={input} />);
    fireEvent.keyDown(pin, { key: " " });
    expect(onOpen).toHaveBeenLastCalledWith(2, expect.any(String), expect.anything());
    fireEvent.click(getByRole("button", { name: "RUN (reset)" }));
    expect(input.onReset).toHaveBeenCalled();
    expect(getByRole("button", { name: "RUN (reset)" }).closest(".pico-board-footer")).not.toBeNull();
  });
});
