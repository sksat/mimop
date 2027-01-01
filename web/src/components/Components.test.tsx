import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Components } from "./Components";

const specs = ["spi-loopback,sck=PA5,mosi=PA7,miso=PA6,cs=PA4", "24c02@0x50,scl=PB6,sda=PB7"];
const props = { board: "blue-pill" as const, specs, supported: true, componentStatus: [
  { index: 0, spec: specs[0], instance: "SPI1", routed: true, everRouted: true, selected: false },
  { index: 1, spec: specs[1], instance: "I2C1", routed: false, everRouted: false, selected: null },
], running: false, busy: false, onChange: vi.fn() };
const kind = (name: string) => screen.getByRole("button", { name: new RegExp(`^${name}`) });
const add = () => fireEvent.click(screen.getByRole("button", { name: "Add" }));

it("shows what is connected, to which pins and whether the firmware uses it", () => {
  const { rerender } = render(<Components {...props} />);
  for (const text of ["spi-loopback", "EEPROM (24C02)", "SCL PB6, SDA PB7", "SPI1, connected, CS inactive", "I2C1, pins not set up by the firmware"]) {
    expect(screen.getByText(text)).toBeVisible();
  }
  fireEvent.click(screen.getByRole("button", { name: "Remove spi-loopback" }));
  expect(props.onChange).toHaveBeenCalledWith([specs[1]]);
  rerender(<Components {...props} specs={[specs[1]]} componentStatus={[]} />);
  expect(screen.getByText("Starts with the next firmware")).toBeVisible();
});

it("explains each component before it is chosen", () => {
  render(<Components {...props} specs={[]} componentStatus={[]} />);
  expect(kind("Push button")).toHaveTextContent("Drives one pin while you press it");
  expect(kind("Flash memory")).toHaveTextContent("W25Q16, 2 MiB, SPI");
  expect(screen.queryByRole("button", { name: "Add" })).toBeNull();
});

it("adds the same component several times on free pins", () => {
  let current: string[] = [];
  const onChange = vi.fn((next: string[]) => { current = next; });
  const { rerender } = render(<Components {...props} board="pico" specs={current} componentStatus={[]} onChange={onChange} />);
  for (let i = 0; i < 3; i++) {
    fireEvent.click(kind("Push button"));
    add();
    rerender(<Components {...props} board="pico" specs={current} componentStatus={[]} onChange={onChange} />);
  }
  expect(current).toEqual(["button,pin=GP7,name=A", "button,pin=GP2,name=B", "button,pin=GP3,name=C"]);
  fireEvent.click(kind("Push button"));
  const taken = within(screen.getByLabelText("Pin")).getByRole("option", { name: "GP2: Push button B" });
  expect(taken).toBeDisabled();
  expect(kind("Flash memory")).toBeEnabled();
});

it("keeps a component that the user cannot finish out of the board", () => {
  render(<Components {...props} board="pico" specs={[]} componentStatus={[]} />);
  fireEvent.click(kind("Push button"));
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "no spaces" } });
  expect(screen.getByRole("alert")).toHaveTextContent("letters, digits");
  expect(screen.getByRole("button", { name: "Add" })).toBeDisabled();
});

it("takes a CLI spec for what the form does not offer", () => {
  render(<Components {...props} specs={[specs[1]]} componentStatus={[]} />);
  const input = screen.getByLabelText("Component spec");
  fireEvent.change(input, { target: { value: "x".repeat(129) } });
  expect(screen.getByRole("alert")).toHaveTextContent("128");
  expect(screen.getByText("Add spec")).toBeDisabled();
  fireEvent.change(input, { target: { value: specs[0] } });
  fireEvent.click(screen.getByText("Add spec"));
  expect(props.onChange).toHaveBeenLastCalledWith([specs[1], specs[0]]);
});

it("hides unsupported boards and explains disabled controls and errors", () => {
  const { rerender, container } = render(<Components {...props} supported={false} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<Components {...props} running error="line 1: invalid pin" />);
  expect(screen.getByRole("alert")).toHaveTextContent("line 1: invalid pin");
  expect(screen.getByText(/Pause before changing/)).toBeVisible();
  for (const button of screen.getAllByRole("button")) expect(button).toBeDisabled();
  rerender(<Components {...props} busy />);
  expect(kind("EEPROM")).toBeDisabled();
});

it("matches normalized pin aliases by device index", () => {
  render(<Components {...props} specs={["24c02@0x50,scl=D15,sda=D14"]} componentStatus={[{ ...props.componentStatus[1], index: 0 }]} />);
  expect(screen.getByText(/^I2C1/)).toBeVisible();
});

it("explains disconnected pads", () => {
  const reason = "SCL PB6 (I2C1_SCL): MODER=input, needs AF4";
  render(<Components {...props} componentStatus={[props.componentStatus[0], { ...props.componentStatus[1], signals: [
    { signal: "SCL", pin: "PB6", linked: false, reason },
  ] }]} />);
  expect(screen.getByText(reason)).toBeVisible();
});

it("passes FMC image bytes separately from the component spec", async () => {
  const onChange = vi.fn();
  render(<Components {...props} board="nucleo-h743zi2" specs={[]} componentStatus={[]} onChange={onChange} />);
  fireEvent.click(kind("SRAM"));
  const bytes = new Uint8Array([1, 2, 3, 4]);
  const file = new File([bytes], "initial.bin");
  Object.defineProperty(file, "arrayBuffer", { value: async () => bytes.buffer });
  fireEvent.change(screen.getByLabelText("Initial image"), { target: { files: [file] } });
  await screen.findByText("4 bytes");
  add();
  expect(onChange).toHaveBeenCalledWith(["sram,bank=1,image=upload-sram-1"], bytes);
});
