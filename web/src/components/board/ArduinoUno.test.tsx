import { render } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { ArduinoUnoBoard } from "./ArduinoUno";

describe("ArduinoUnoBoard — UI-6 GPIO overlay", () => {
  it("does not mark any pin active when gpio is undefined", () => {
    const { container } = render(<ArduinoUnoBoard ledOn={false} />);
    expect(container.querySelector("[data-gpio-active]")).toBeNull();
  });

  it("lights up D13 (PB5 → linear MCU pin 5) when set in outputLo + outputEnableLo", () => {
    const bit = 1 << 5; // PB5 → linear 5
    const { container } = render(
      <ArduinoUnoBoard
        ledOn={true}
        gpio={{ pinCount: 23, outputLo: bit, outputEnableLo: bit }}
      />,
    );
    const d13 = container.querySelector('[data-pin-label="D13"]');
    expect(d13).not.toBeNull();
    expect(d13?.getAttribute("data-gpio-active")).toBe("true");

    // D12 (PB4 → linear 4) not driven → dark.
    const d12 = container.querySelector('[data-pin-label="D12"]');
    expect(d12?.getAttribute("data-gpio-active")).toBeNull();
  });

  it("lights up D0 (PD0 → linear 15) using outputLo bit 15", () => {
    const bit = 1 << 15;
    const { container } = render(
      <ArduinoUnoBoard
        ledOn={false}
        gpio={{ pinCount: 23, outputLo: bit, outputEnableLo: bit }}
      />,
    );
    const d0 = container.querySelector('[data-pin-label="D0"]');
    expect(d0?.getAttribute("data-gpio-active")).toBe("true");
  });

  it("lights up A0 (PC0 → linear 8) using outputLo bit 8", () => {
    const bit = 1 << 8;
    const { container } = render(
      <ArduinoUnoBoard
        ledOn={false}
        gpio={{ pinCount: 23, outputLo: bit, outputEnableLo: bit }}
      />,
    );
    const a0 = container.querySelector('[data-pin-label="A0"]');
    expect(a0?.getAttribute("data-gpio-active")).toBe("true");
  });

  it("output-enable=0 keeps the pin dark even if output bit is set", () => {
    const bit = 1 << 5;
    const { container } = render(
      <ArduinoUnoBoard
        ledOn={false}
        gpio={{ pinCount: 23, outputLo: bit, outputEnableLo: 0 }}
      />,
    );
    expect(
      container
        .querySelector('[data-pin-label="D13"]')
        ?.getAttribute("data-gpio-active"),
    ).toBeNull();
  });
});
