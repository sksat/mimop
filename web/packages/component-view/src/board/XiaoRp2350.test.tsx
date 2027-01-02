import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { XiaoRp2350Board } from "./XiaoRp2350";
import { XiaoBoard } from "./Xiao";

function pinLabels(container: HTMLElement): string[] {
  return Array.from(container.querySelectorAll("[data-pin-label]")).map(
    (g) => g.getAttribute("data-pin-label") ?? "",
  );
}

describe("XiaoRp2350Board", () => {
  it("renders its own board art, distinct from the XIAO RP2040 art", () => {
    const { container: rp2350 } = render(<XiaoRp2350Board ledOn={false} />);
    const { container: rp2040 } = render(
      <XiaoBoard ledOn={undefined} ledRgb={undefined} />,
    );
    expect(
      rp2350.querySelector('[data-board-art="xiao-rp2350"]'),
    ).not.toBeNull();
    expect(rp2350.querySelector('[data-board-art="xiao-rp2040"]')).toBeNull();
    expect(
      rp2040.querySelector('[data-board-art="xiao-rp2040"]'),
    ).not.toBeNull();
  });

  it("carries the XIAO RP2350 silkscreen, not the RP2040 one", () => {
    const { container } = render(<XiaoRp2350Board ledOn={false} />);
    const svg = container.querySelector(".pico-board-svg");
    expect(svg).not.toBeNull();
    expect(svg?.textContent).toContain("XIAO-RP2350");
    expect(svg?.textContent).not.toContain("RP2040");
  });

  it("names the board in the footer badge", () => {
    const { container } = render(<XiaoRp2350Board ledOn={false} />);
    expect(container.querySelector(".pico-board-footer")?.textContent).toContain(
      "Seeed Studio XIAO RP2350",
    );
  });

  it("renders the 14-pin XIAO header from XiaoRp2350Meta::PIN_MAP", () => {
    // board/xiao-rp2350/src/lib.rs:47 — physical pins 1..14.
    const { container } = render(<XiaoRp2350Board ledOn={false} />);
    expect(pinLabels(container)).toEqual([
      "D0/A0",
      "D1/A1",
      "D2/A2",
      "D3",
      "D4/SDA",
      "D5/SCL",
      "D6/TX",
      "5V",
      "GND",
      "3V3",
      "D10/MOSI",
      "D9/MISO",
      "D8/SCK",
      "D7/RX",
    ]);
  });

  it("labels D3 without an ADC channel, unlike the XIAO RP2040", () => {
    // The one pinout divergence in the XIAO family: RP2040 D3 is
    // GPIO29/ADC3, RP2350 D3 is GPIO5 with no ADC (the RP2350's ADC
    // only covers GPIO26-29). See board/xiao-rp2350/src/lib.rs:60.
    const { container: rp2350 } = render(<XiaoRp2350Board ledOn={false} />);
    const { container: rp2040 } = render(
      <XiaoBoard ledOn={undefined} ledRgb={undefined} />,
    );
    expect(pinLabels(rp2350)).toContain("D3");
    expect(pinLabels(rp2350)).not.toContain("D3/A3");
    expect(pinLabels(rp2040)).toContain("D3/A3");
  });

  it("shows the GP25 user LED status", () => {
    const { container: off } = render(<XiaoRp2350Board ledOn={false} />);
    expect(off.textContent).toContain("User LED (GP25)");
    expect(off.querySelector(".led-status-text")?.textContent).toContain("OFF");
    const { container: on } = render(<XiaoRp2350Board ledOn={true} />);
    expect(on.querySelector(".led-status-text")?.textContent).toContain("ON");
  });

  it("shows the colour of the WS2812", () => {
    const gpio = { pinCount: 48, outputLo: 0, outputEnableLo: 0 };
    const art = () => container.querySelector<SVGElement>(".board-pixel")!.style.fill;
    const { container, rerender } = render(<XiaoRp2350Board ledOn={false} gpio={{ ...gpio, pixels: [0, 0, 0] }} />);
    expect(screen.getByRole("img", { name: "WS2812: #000000" })).toBeInTheDocument();
    expect(art()).toBe("");
    rerender(<XiaoRp2350Board ledOn={false} gpio={{ ...gpio, pixels: [0, 16, 255] }} />);
    expect(screen.getByRole("img", { name: "WS2812: #0010ff" })).toBeInTheDocument();
    expect(art()).toMatch(/#0010ff|rgb\(0, 16, 255\)/);
  });

  it("has no RGB channel indicators (single user LED board)", () => {
    // The XIAO RP2040 breaks out three discrete R/G/B dies; the RP2350
    // replaces them with one yellow user LED plus a serial WS2812 that
    // cannot be reduced to three on/off channels.
    const { container } = render(<XiaoRp2350Board ledOn={true} />);
    expect(container.querySelectorAll(".xiao-led-indicator")).toHaveLength(0);
  });

  it("glows the user LED when ledOn=true and leaves it dark otherwise", () => {
    const { container: on } = render(<XiaoRp2350Board ledOn={true} />);
    const litLed = on.querySelector(".xiao-user-led") as SVGElement | null;
    expect(litLed).not.toBeNull();
    expect(litLed!.style.filter).toContain("drop-shadow");

    const { container: off } = render(<XiaoRp2350Board ledOn={false} />);
    const darkLed = off.querySelector(".xiao-user-led") as SVGElement | null;
    expect(darkLed).not.toBeNull();
    expect(darkLed!.style.filter).toBe("");
  });

  it("lights active pins from a 48-pin RP2350 GPIO snapshot", () => {
    // D0 is GPIO26 (lo bank). Only GPIO0-28 reach the XIAO header, so a
    // fully-set hi bank must not light any label.
    const { container } = render(
      <XiaoRp2350Board
        ledOn={false}
        gpio={{
          pinCount: 48,
          outputLo: 1 << 26,
          outputEnableLo: 1 << 26,
          outputHi: 0xffff,
          outputEnableHi: 0xffff,
        }}
      />,
    );
    expect(
      container
        .querySelector('[data-pin-label="D0/A0"]')
        ?.getAttribute("data-gpio-active"),
    ).toBe("true");
    expect(
      container
        .querySelector('[data-pin-label="D1/A1"]')
        ?.getAttribute("data-gpio-active"),
    ).toBeNull();
    expect(
      container.querySelectorAll("[data-gpio-active]"),
    ).toHaveLength(1);
  });

  it("maps D3 to GPIO5, not GPIO29", () => {
    const { container } = render(
      <XiaoRp2350Board
        ledOn={false}
        gpio={{
          pinCount: 48,
          outputLo: 1 << 5,
          outputEnableLo: 1 << 5,
          outputHi: 0,
          outputEnableHi: 0,
        }}
      />,
    );
    expect(
      container
        .querySelector('[data-pin-label="D3"]')
        ?.getAttribute("data-gpio-active"),
    ).toBe("true");
  });

  it("renders the pinout toggle", () => {
    const { container } = render(<XiaoRp2350Board ledOn={false} />);
    expect(container.querySelector(".pico-label-toggle")?.textContent).toBe(
      "Hide Pinout",
    );
  });
});
