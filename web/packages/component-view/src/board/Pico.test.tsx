import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { PicoBoard } from "./Pico";

// Mock the SVG raw import
vi.mock("./assets/board-rp-pico.svg?raw", () => ({
  default:
    '<svg viewBox="155 0 410 975"><circle class="cls-20" cx="252" cy="120" r="5" fill="#56b039"/></svg>',
}));

describe("PicoBoard", () => {
  it("shows an applied ADC level beside GP26 without changing its digital click", () => {
    const onPin = vi.fn();
    const input = { enabled: true, driven: new Map<number, "high" | "low">(), analogByPin: new Map([[26, 1650]]), onPin };
    const { container, rerender } = render(<PicoBoard ledOn={false} input={input} />);
    const pin = container.querySelector('[data-pin-label="GP26"]')!;
    expect(pin.querySelector(".board-adc-badge")?.textContent).toBe("1.65 V");
    const before = pin.querySelector("[data-pin-name]")!.outerHTML;
    rerender(<PicoBoard ledOn={false} input={{ ...input, analogByPin: undefined, driven: new Map([[26, "low"]]) }} />);
    expect(pin.querySelector("[data-pin-name]")!.outerHTML).toBe(before);
    expect(pin.querySelector(".board-pin-badge")?.textContent).toBe("Low");
    rerender(<PicoBoard ledOn={false} input={input} />);
    fireEvent.click(pin);
    expect(onPin).toHaveBeenCalledExactlyOnceWith(26, expect.any(String), expect.anything());
  });
  it("holds BOOTSEL on the drawing and offers BOOTSEL mode below it", () => {
    const onButton = vi.fn(), onBootsel = vi.fn();
    render(<PicoBoard ledOn={false} input={{ enabled: true, buttons: ["bootsel"], onButton, onBootsel }} />);
    const button = screen.getByRole("button", { name: "BOOTSEL" });
    fireEvent.pointerDown(button, { button: 0 });
    fireEvent.pointerUp(button, { button: 0 });
    expect(onButton.mock.calls).toEqual([["bootsel", true], ["bootsel", false]]);
    fireEvent.click(screen.getByRole("button", { name: "BOOTSEL mode" }));
    expect(onBootsel).toHaveBeenCalledOnce();
  });

  it("renders the board SVG", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const svgContainer = container.querySelector(".pico-board-svg");
    expect(svgContainer).not.toBeNull();
    expect(svgContainer?.querySelector("svg")).not.toBeNull();
  });

  it("shows LED status OFF when ledOn=false", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("OFF")).toBeInTheDocument();
    expect(screen.getByText("GPIO25 LED:")).toBeInTheDocument();
  });

  it("shows LED status ON when ledOn=true", () => {
    render(<PicoBoard ledOn={true} />);
    expect(screen.getByText("ON")).toBeInTheDocument();
  });

  it("does not show LED status when ledOn is undefined", () => {
    render(<PicoBoard ledOn={undefined} />);
    expect(screen.queryByText("ON")).not.toBeInTheDocument();
    expect(screen.queryByText("OFF")).not.toBeInTheDocument();
  });

  it("applies LED glow effect when ledOn=true", () => {
    const { container } = render(<PicoBoard ledOn={true} />);
    const ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement).not.toBeNull();
    // jsdom normalizes hex to rgb
    expect(ledElement.style.fill).toMatch(/^(#66ff99|rgb\(102, 255, 153\))$/);
    expect(ledElement.style.filter).toContain("drop-shadow");
  });

  it("clears LED effect when ledOn=false", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement).not.toBeNull();
    expect(ledElement.style.fill).toBe("");
    expect(ledElement.style.filter).toBe("");
  });

  it("shows pin labels by default", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const labelsOverlay = container.querySelector(".pico-board-labels");
    expect(labelsOverlay).not.toBeNull();
  });

  it("renders all 20 left pin labels", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("GP0")).toBeInTheDocument();
    expect(screen.getByText("GP15")).toBeInTheDocument();
  });

  it("renders all 20 right pin labels", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("VBUS")).toBeInTheDocument();
    expect(screen.getByText("GP16")).toBeInTheDocument();
    expect(screen.getByText("3V3")).toBeInTheDocument();
    expect(screen.getByText("ADC_VREF")).toBeInTheDocument();
  });

  it("renders debug pin labels", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("SWCLK")).toBeInTheDocument();
    expect(screen.getByText("SWDIO")).toBeInTheDocument();
  });

  it("hides pin labels when toggle button clicked", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const toggleBtn = screen.getByRole("button", { name: /hide pin labels/i });
    expect(toggleBtn).toBeInTheDocument();

    fireEvent.click(toggleBtn);

    const labelsOverlay = container.querySelector(".pico-board-labels");
    expect(labelsOverlay).toBeNull();
    expect(
      screen.getByRole("button", { name: /show pin labels/i }),
    ).toBeInTheDocument();
  });

  it("shows pin labels again when toggle clicked twice", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const toggleBtn = screen.getByRole("button", { name: /hide pin labels/i });

    fireEvent.click(toggleBtn);
    expect(container.querySelector(".pico-board-labels")).toBeNull();

    fireEvent.click(
      screen.getByRole("button", { name: /show pin labels/i }),
    );
    expect(container.querySelector(".pico-board-labels")).not.toBeNull();
  });

  // ---- UI-6: GPIO active-pin overlay ----
  it("marks GPIO25 pin group with data-gpio-active when set", () => {
    // GP25 is not on the header, so use GP0 (gpio=0) for the assertion:
    // set outputLo bit 0 and outputEnableLo bit 0, expect GP0's group
    // to carry data-gpio-active.
    const { container } = render(
      <PicoBoard
        ledOn={false}
        gpio={{ pinCount: 30, outputLo: 1, outputEnableLo: 1 }}
      />,
    );
    const gp0 = container.querySelector('[data-pin-label="GP0"]');
    expect(gp0).not.toBeNull();
    expect(gp0?.getAttribute("data-gpio-active")).toBe("true");

    // GP1 not driven → no overlay.
    const gp1 = container.querySelector('[data-pin-label="GP1"]');
    expect(gp1?.getAttribute("data-gpio-active")).toBeNull();
  });

  it("output-enable=0 keeps the pin overlay off even if output bit is set", () => {
    // Input mode with a stale output bit must not light up as active.
    const { container } = render(
      <PicoBoard
        ledOn={false}
        gpio={{ pinCount: 30, outputLo: 1, outputEnableLo: 0 }}
      />,
    );
    const gp0 = container.querySelector('[data-pin-label="GP0"]');
    expect(gp0?.getAttribute("data-gpio-active")).toBeNull();
  });

  it("gpio undefined preserves the pre-UI-6 look (no active markers)", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    expect(
      container.querySelector("[data-gpio-active]"),
    ).toBeNull();
  });

  it("respects pinCount — pins outside range never light up", () => {
    // pinCount=1 → only GP0 lookups are valid; even if bit 1 is set,
    // GP1 must stay dark because the snapshot doesn't cover it.
    const { container } = render(
      <PicoBoard
        ledOn={false}
        gpio={{ pinCount: 1, outputLo: 0b11, outputEnableLo: 0b11 }}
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

  it("updates LED state on prop change", () => {
    const { container, rerender } = render(<PicoBoard ledOn={false} />);
    let ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement.style.fill).toBe("");

    rerender(<PicoBoard ledOn={true} />);
    // Re-query in case the DOM node was replaced
    ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement.style.fill).toMatch(/^(#66ff99|rgb\(102, 255, 153\))$/);
  });
});

it("holds RUN low until the pin is clicked again", () => {
  const onButton = vi.fn();
  const input = { enabled: true, driven: new Map(), onButton, buttons: ["bootsel", "run", "3v3_en"] };
  const { rerender } = render(<PicoBoard ledOn={false} input={input} />);
  const run = screen.getByRole("switch", { name: "Hold RUN low" });
  expect(run).not.toBeChecked();
  fireEvent.click(run);
  expect(onButton).toHaveBeenLastCalledWith("run", true);
  rerender(<PicoBoard ledOn={false} input={{ ...input, heldPins: ["run"] }} />);
  expect(run).toBeChecked();
  expect(screen.getByRole("switch", { name: "Hold 3V3_EN low" })).not.toBeChecked();
  fireEvent.keyDown(run, { key: "Enter" });
  expect(onButton).toHaveBeenLastCalledWith("run", false);
  rerender(<PicoBoard ledOn={false} input={{ ...input, buttons: [] }} />);
  expect(screen.queryByRole("switch")).toBeNull();
});

it("reserves RUN's place while board capabilities are pending", () => {
  const { container, rerender } = render(<PicoBoard ledOn={undefined} />);
  const reset = container.querySelector(".board-reset");
  expect(reset).not.toBeVisible();
  rerender(<PicoBoard ledOn={false} input={{
    enabled: false, driven: new Map(), onReset: () => {},
  }} />);
  expect(reset).toBeVisible();
  expect(reset).toBeDisabled();
});

it("operates the MCU socket only with USB capability and control", () => {
  const onUsbCable = vi.fn();
  const input = { enabled:true, driven:new Map(), onUsbCable };
  const { rerender } = render(<PicoBoard ledOn={false} input={input} />);
  const socket = screen.getByRole("button", { name:"Connect USB" });
  fireEvent.keyDown(socket, { key:" " });
  expect(onUsbCable).toHaveBeenCalledWith(true);
  rerender(<PicoBoard ledOn={false} input={{...input, usbCable:true}} />);
  fireEvent.click(screen.getByRole("button", { name:"Disconnect USB" }));
  expect(onUsbCable).toHaveBeenLastCalledWith(false);
  rerender(<PicoBoard ledOn={false} input={{...input, enabled:false}} />);
  fireEvent.click(screen.getByRole("button", { name:"Connect USB" }));
  expect(onUsbCable).toHaveBeenCalledTimes(2);
  rerender(<PicoBoard ledOn={false} input={{...input, onUsbCable: undefined}} />);
  expect(screen.queryByRole("button", { name:"Connect USB" })).toBeNull();
});
