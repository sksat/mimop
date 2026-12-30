import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { Nucleo64Board } from "./Nucleo64Board";
import { Nucleo144Board } from "./Nucleo144Board";
import { BluePillBoard } from "./BluePillBoard";
import { ComponentPins } from "./ComponentPins";
import { componentPins, headerSignal } from "../../connected/busComponents";

it("names the pins only and marks pending aliases and live canonical pins on Arduino headers", () => {
  const specs = ["24c02,scl=D15,sda=PB9"];
  const art = <Nucleo64Board board="nucleo-l476rg" ledOn={false} />;
  const view = render(<ComponentPins.Provider value={componentPins(specs, [], "nucleo-l476rg")}>{art}</ComponentPins.Provider>);
  expect(view.container.querySelector('[data-pin-label="D15/PB8"] text')).toHaveTextContent("D15/PB8");
  expect(view.container.querySelector('[data-pin-label="D15/PB8"] title')).toHaveTextContent("SCL");
  view.rerender(<ComponentPins.Provider value={componentPins(specs, [{
    index: 0, spec: specs[0], instance: "I2C1", selected: null, routed: false, everRouted: false,
    signals: [{ signal: "SDA", pin: "PB9", linked: true, reason: null }],
  }])}>{art}</ComponentPins.Provider>);
  expect(view.container.querySelector('[data-pin-label="D14/PB9"] [data-linked="true"]')).toBeInTheDocument();
});

it("matches canonical pads on Blue Pill and H743 headers", () => {
  const pins = componentPins(["24c02,scl=PB6,sda=PB7", "spi-echo,sck=PE12,mosi=PB5"], []);
  const { container } = render(<ComponentPins.Provider value={pins}>
    <BluePillBoard ledOn={false} />
    <Nucleo144Board />
  </ComponentPins.Provider>);
  expect(container.querySelector('[data-pin-label="B6"] title')).toHaveTextContent("SCL");
  expect(container.querySelector('[data-pin-label="D11/PB5"] title')).toHaveTextContent("MOSI");
  expect(container.querySelector('[data-pin-label="D39/PE12"] title')).toHaveTextContent("SCK");
});

it("keys pending signals by board pad and preserves unknown labels", () => {
  const pins = componentPins(["24c02,scl=D15,sda=UNKNOWN"], [], "nucleo-l476rg");
  expect(pins.get("PB8")).toMatchObject({ pin: "PB8", signal: "SCL" });
  expect(pins.get("UNKNOWN")?.signal).toBe("SDA");
  expect(componentPins(["24c02,scl=B6,sda=B7"], [], "blue-pill").has("PB6")).toBe(true);
  const zio = componentPins(["spi-echo,sck=D39,mosi=D11"], [], "nucleo-h743zi2");
  expect(zio.get("PE12")?.signal).toBe("SCK");
});

it("matches GPIO indices beyond port D", () => {
  const pins = componentPins(["spi-echo,sck=PE12,mosi=PB5"], []);
  expect(headerSignal(pins, "D39", 76)?.signal).toBe("SCK");
});
