import { render } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { Pico2Board } from "./Pico2";
import { PicoBoard } from "./Pico";

function pinLabels(container: HTMLElement): string[] {
  return Array.from(container.querySelectorAll("[data-pin-label]")).map(
    (g) => g.getAttribute("data-pin-label") ?? "",
  );
}

describe("Pico2Board", () => {
  it("renders its own board art, distinct from the Pico 1 art", () => {
    const { container: pico2 } = render(<Pico2Board ledOn={false} />);
    const { container: pico } = render(<PicoBoard ledOn={false} />);
    expect(
      pico2.querySelector('[data-board-art="rp-pico2"]'),
    ).not.toBeNull();
    expect(pico.querySelector('[data-board-art="rp-pico"]')).not.toBeNull();
    expect(pico2.querySelector('[data-board-art="rp-pico"]')).toBeNull();
  });

  it("carries the Pico 2 silkscreen and the RP2350 chip marking", () => {
    const { container } = render(<Pico2Board ledOn={false} />);
    const svg = container.querySelector(".pico-board-svg");
    expect(svg).not.toBeNull();
    expect(svg?.textContent).toContain("Raspberry Pi Pico 2");
    expect(svg?.textContent).toContain("RP2350");
    expect(svg?.textContent).not.toContain("RP2040");
  });

  it("keeps the Pico 1 40-pin header layout (same pinout, same order)", () => {
    // The Pico 2 is pin-compatible with the Pico 1: identical 40-pin
    // header, identical GP numbering, identical debug pads. Only the
    // silkscreen differs, so the pin overlay must stay in lockstep.
    const { container: pico2 } = render(<Pico2Board ledOn={false} />);
    const { container: pico } = render(<PicoBoard ledOn={false} />);
    expect(pinLabels(pico2)).toEqual(pinLabels(pico));
    expect(pinLabels(pico2)).toHaveLength(40);
  });

  it("renders the debug pads on the bottom edge", () => {
    const { container } = render(<Pico2Board ledOn={false} />);
    const text = container.querySelector(".pico-board-labels")?.textContent;
    expect(text).toContain("SWCLK");
    expect(text).toContain("SWDIO");
  });

  it.each(["SWCLK", "GND", "SWDIO"])("writes %s downwards from its pad, inside the drawing", (name) => {
    const { container } = render(<Pico2Board ledOn={false} />);
    const viewBox = container.querySelector(".pico-board-labels")!.getAttribute("viewBox");
    expect(container.querySelector(".pico-board-svg svg")!.getAttribute("viewBox")).toBe(viewBox);
    const text = [...container.querySelectorAll("[data-pin-name][transform]")].find((t) => t.textContent === name)!;
    expect(text.getAttribute("transform")).toMatch(/^rotate\(90 /);
    const rect = text.previousElementSibling!;
    const box = ["x", "y", "width", "height"].map((a) => Number(rect.getAttribute(a)));
    expect(box[2]).toBeLessThan(46.59);
    expect(box[3]).toBeGreaterThan(name.length * 15);
    expect(box[1]! + box[3]!).toBeLessThanOrEqual(Number(viewBox!.split(" ")[3]));
  });

  it("shows the GPIO25 LED status", () => {
    const { container: off } = render(<Pico2Board ledOn={false} />);
    expect(off.textContent).toContain("GPIO25 LED:");
    expect(off.querySelector(".led-status-text")?.textContent).toContain(
      "OFF",
    );
    const { container: on } = render(<Pico2Board ledOn={true} />);
    expect(on.querySelector(".led-status-text")?.textContent).toContain("ON");
  });

  it("applies the LED glow to the onboard LED when ledOn=true", () => {
    const { container } = render(<Pico2Board ledOn={true} />);
    const led = container.querySelector(".cls-20") as SVGElement | null;
    expect(led).not.toBeNull();
    expect(led!.style.filter).toContain("drop-shadow");
  });

  it("leaves the LED unglowed when ledOn=false", () => {
    const { container } = render(<Pico2Board ledOn={false} />);
    const led = container.querySelector(".cls-20") as SVGElement | null;
    expect(led!.style.filter).toBe("");
  });

  it("lights active pins from a 48-pin RP2350 GPIO snapshot", () => {
    // RP2350 boards report pinCount 48 with a split lo/hi word. Only
    // GP0-GP28 reach the header, so the hi bank never lights a label —
    // but the lo bank must behave exactly like the Pico 1.
    const { container } = render(
      <Pico2Board
        ledOn={false}
        gpio={{
          pinCount: 48,
          outputLo: 1,
          outputEnableLo: 1,
          outputHi: 0xffff,
          outputEnableHi: 0xffff,
        }}
      />,
    );
    expect(
      container
        .querySelector('[data-pin-label="GP0"]')
        ?.getAttribute("data-gpio-active"),
    ).toBe("true");
    expect(
      container
        .querySelector('[data-pin-label="GP1"]')
        ?.getAttribute("data-gpio-active"),
    ).toBeNull();
  });
});
