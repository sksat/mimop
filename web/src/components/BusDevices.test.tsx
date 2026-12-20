import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { BusDevices } from "./BusDevices";

const specs = ["spi-loopback,sck=PA5,mosi=PA7,miso=PA6,cs=PA4", "24c02@0x50,scl=PB6,sda=PB7"];
const props = { board: "blue-pill" as const, specs, supported: true, devices: [
  { index: 0, spec: specs[0], instance: "SPI1", routed: true, everRouted: true, selected: false },
  { index: 1, spec: specs[1], instance: "I2C1", routed: false, everRouted: false, selected: null },
], running: false, busy: false, onChange: vi.fn() };

it("shows live routing and CS, edits configured specs even before load", () => {
  const { rerender } = render(<BusDevices {...props} />);
  fireEvent.click(screen.getByText("SPI / I2C devices"));
  for (const label of [...specs, "SPI1", "I2C1", "routed", "pins not muxed", "CS inactive"]) expect(screen.getByText(label)).toBeVisible();
  fireEvent.click(screen.getAllByRole("button", { name: /Remove/ })[0]);
  expect(props.onChange).toHaveBeenCalledWith([specs[1]]);
  rerender(<BusDevices {...props} specs={[specs[1]]} devices={[]} />);
  const input = screen.getByLabelText("Device spec");
  expect(document.getElementById(input.getAttribute("list")!)?.children).toHaveLength(2);
  fireEvent.change(input, { target: { value: specs[0] } });
  fireEvent.click(screen.getByText("Add"));
  expect(props.onChange).toHaveBeenLastCalledWith([specs[1], specs[0]]);
});

it("hides unsupported boards and explains disabled controls and errors", () => {
  const { rerender, container } = render(<BusDevices {...props} supported={false} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<BusDevices {...props} running error="line 1: invalid pin" />);
  fireEvent.click(screen.getByText("SPI / I2C devices"));
  expect(screen.getByRole("alert")).toHaveTextContent("line 1: invalid pin");
  expect(screen.getByText(/Pause before changing/)).toBeVisible();
  expect(screen.getByLabelText("Device spec")).toBeDisabled();
  for (const button of screen.getAllByRole("button")) expect(button).toBeDisabled();
  rerender(<BusDevices {...props} busy />);
  expect(screen.getByLabelText("Device spec")).toBeDisabled();
});

it("matches normalized pin aliases by device index", () => {
  render(<BusDevices {...props} specs={["24c02@0x50,scl=D15,sda=D14"]} devices={[{ ...props.devices[1], index: 0 }]} />);
  fireEvent.click(screen.getByText("SPI / I2C devices"));
  expect(screen.getByText("I2C1")).toBeVisible();
});

it("explains disconnected pads and oversized specs", () => {
  const reason = "SCL PB6 (I2C1_SCL): MODER=input, needs AF4";
  render(<BusDevices {...props} devices={[props.devices[0], { ...props.devices[1], signals: [
    { signal: "SCL", pin: "PB6", linked: false, reason },
  ] }]} />);
  fireEvent.click(screen.getByText("SPI / I2C devices"));
  expect(screen.getByText(reason)).toBeVisible();
  fireEvent.change(screen.getByLabelText("Device spec"), { target: { value: "x".repeat(129) } });
  expect(screen.getByRole("alert")).toHaveTextContent("128");
  expect(screen.getByText("Add")).toBeDisabled();
});
