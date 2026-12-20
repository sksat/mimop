import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { Nucleo64Board } from "./Nucleo64Board";
import { Nucleo144Board } from "./Nucleo144Board";
import { BluePillBoard } from "./BluePillBoard";
import { DevicePins } from "./DevicePins";
import { devicePins } from "../../devices/busDevices";

it("marks pending aliases and live canonical pins on Arduino headers", () => {
  const specs = ["24c02,scl=D15,sda=PB9"];
  const art = <Nucleo64Board board="nucleo-l476rg" ledOn={false} />;
  const view = render(<DevicePins.Provider value={devicePins(specs, [])}>{art}</DevicePins.Provider>);
  expect(view.container.querySelector('[data-pin-label="D15"]')).toHaveTextContent("SCL");
  view.rerender(<DevicePins.Provider value={devicePins(specs, [{
    index: 0, spec: specs[0], instance: "I2C1", selected: null, routed: false, everRouted: false,
    signals: [{ signal: "SDA", pin: "PB9", linked: true, reason: null }],
  }])}>{art}</DevicePins.Provider>);
  expect(view.container.querySelector('[data-pin-label="D14"] [data-linked="true"]')).toHaveTextContent("SDA");
});

it("matches canonical pads on Blue Pill and H743 headers", () => {
  const pins = devicePins(["24c02,scl=PB6,sda=PB7", "spi-echo,sck=PE12,mosi=PB5"], []);
  const { container } = render(<DevicePins.Provider value={pins}>
    <BluePillBoard ledOn={false} />
    <Nucleo144Board />
  </DevicePins.Provider>);
  expect(container.querySelector('[data-pin-label="B6"] tspan')).toHaveTextContent("SCL");
  expect(container.querySelector('[data-pin-label="D11/PB5"] tspan')).toHaveTextContent("MOSI");
  expect(container.querySelector('[data-pin-label="D39/PE12"] tspan')).toHaveTextContent("SCK");
});
