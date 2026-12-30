import { render } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { ArduinoUnoBoard } from "./ArduinoUno";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

it("shows an applied analog level at A0", () => {
  const input = { enabled: true, driven: new Map(), analogByPin: new Map([[8, 2500]]), onDrive: () => {},
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const { container } = render(<ArduinoUnoBoard ledOn={false} input={input} />);
  expect(container.querySelector(".board-adc-badge")?.textContent).toBe("2.5 V");
});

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
    const d13 = container.querySelector('[data-pin-label="D13/SCK"]');
    expect(d13).not.toBeNull();
    expect(d13?.getAttribute("data-gpio-active")).toBe("true");

    // D12 (PB4 → linear 4) not driven → dark.
    const d12 = container.querySelector('[data-pin-label="D12/MISO"]');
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
    const d0 = container.querySelector('[data-pin-label="D0/RX"]');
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
        .querySelector('[data-pin-label="D13/SCK"]')
        ?.getAttribute("data-gpio-active"),
    ).toBeNull();
  });
});

it("drives the MCU pin represented by D2 and respects disabled input", async () => {
  const { fireEvent } = await import("@testing-library/react");
  const { vi } = await import("vitest");
  const onOpen = vi.fn();
  const input = { enabled: true, driven: new Map<number, "high" | "low">(), onOpen, onDrive: vi.fn(), caps: { gpioDriveLo: 1 << 17, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true }, onReset: vi.fn() };
  const { getByRole, rerender } = render(<ArduinoUnoBoard ledOn={false} input={input} />);
  fireEvent.click(getByRole("button", { name: "D2: released. Open inputs" }));
  expect(getByRole("button", { name: "D2: released. Open inputs" }).querySelector("title")?.textContent).toContain("D2: released");
  expect(getByRole("button", { name: "RESET" }).closest(".pico-board-container svg")).not.toBeNull();
  expect(onOpen).toHaveBeenLastCalledWith(17, expect.any(String), expect.anything());
  input.driven = new Map([[17, "high"]]);
  input.enabled = false;
  rerender(<ArduinoUnoBoard ledOn={false} input={input} />);
  const pin = getByRole("button", { name: "D2: driven high. Unavailable" });
  expect(pin.querySelector(".board-pin-badge")?.textContent).toBe("High");
  fireEvent.click(pin);
  expect(onOpen).toHaveBeenCalledTimes(1);
});
