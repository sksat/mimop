import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { BoardArea } from "../../workbench/BoardArea";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog: vi.fn(), analogPins: new Set([26, 27, 28, 29]),
  caps: { ...EMPTY_INPUT_CAPABILITIES, gpioDriveLo: -1, gpioDriveHi: -1, adcChannels: 15 } };
const props = { input, specs: [], componentStatus: [], gpio: undefined, ledOn: false, ledRgb: undefined };

it("opens without driving and restores focus after switching pins", () => {
  render(<BoardArea board="pico" {...props} />);
  fireEvent.click(screen.getByRole("button", { name: /^GP16:/ }));
  expect(screen.getByText("pin 21")).toBeVisible();
  expect(input.onDrive).not.toHaveBeenCalled();
  const gp = screen.getByRole("button", { name: /^GP26:/ });
  fireEvent.click(gp);
  expect(screen.getByRole("switch")).not.toBeChecked();
  expect(screen.queryByRole("button", { name: "Release" })).toBeNull();
  fireEvent.click(screen.getByRole("switch"));
  expect(input.onDrive).toHaveBeenLastCalledWith(26, "high");
  expect(screen.getByRole("slider")).toHaveAccessibleName("ADC0 (GP26) voltage");
  fireEvent.change(screen.getByLabelText("Pin"), { target: { value: "29" } });
  expect(screen.getByRole("slider")).toHaveAccessibleName("ADC3 (VSYS/3) voltage");
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("button", { name: /^VSYS:/ })).toHaveFocus();
});

it("flips the driven level with one switch and releases it", () => {
  for (const [level, next] of [["high", "low"], ["low", "high"]] as const) {
    const view = render(<BoardArea board="pico" {...props} input={{ ...input, driven: new Map([[16, level]]) }} />);
    fireEvent.click(screen.getByRole("button", { name: /^GP16:/ }));
    fireEvent.click(screen.getByRole("switch"));
    expect(input.onDrive).toHaveBeenLastCalledWith(16, next);
    fireEvent.click(screen.getByRole("button", { name: "Release" }));
    expect(input.onDrive).toHaveBeenLastCalledWith(16, "release");
    view.unmount();
  }
});

it("puts wired controls behind Drive by hand and excludes B1", () => {
  render(<BoardArea board="nucleo-f411re" {...props} specs={["24c02@0x50,scl=PB8,sda=PB9"]} />);
  fireEvent.click(screen.getAllByRole("button", { name: /PB8/ })[0]);
  expect(screen.getByText(/Wired to S(CL|DA) of EEPROM/)).toBeVisible();
  expect(screen.queryByRole("option", { name: /^(B1|PC13)$/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Drive by hand" }));
  expect(screen.getByRole("switch", { name: "Drive high" })).toBeVisible();
  fireEvent.click(document.body);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("tells a pin driven low from one that is not driven", () => {
  for (const [driven, text] of [[new Map(), "Not driven"], [new Map([[16, "low"]]), "Driven low"], [new Map([[16, "high"]]), ""]] as const) {
    const view = render(<BoardArea board="pico" {...props} input={{ ...input, driven: driven as typeof input.driven }} />);
    fireEvent.click(screen.getAllByRole("button", { name: /GP16/ })[0]);
    const level = screen.getByRole("switch", { name: "Drive high" });
    if (text) expect(level).toHaveAccessibleDescription(text);
    else expect(level).not.toHaveAccessibleDescription();
    view.unmount();
  }
});

it("opens the supply voltage input from VSYS", () => {
  render(<BoardArea board="pico" {...props} input={{ ...input, analogByPin: new Map([[29, 1667]]) }} />);
  expect(screen.getByText("5 V")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "VSYS: analog input. Open inputs" }));
  expect(screen.getByRole("dialog", { name: "VSYS" })).toBeVisible();
  expect(screen.getByRole("slider")).toHaveAccessibleName("ADC3 (VSYS/3) voltage");
  expect(screen.queryByRole("switch")).toBeNull();
});

it("sets an ADC pin of the H743 that cannot be driven", () => {
  const caps = { ...input.caps, gpioDriveLo: 1, gpioDriveHi: 0, adcChannels: 0xffcffffc };
  const analogPins = new Set([90, 91]);
  render(<BoardArea board="nucleo-h743zi2" {...props} input={{ ...input, caps, analogPins }} />);
  fireEvent.click(screen.getByRole("button", { name: /PF10: analog input/ }));
  const field = screen.getByRole("spinbutton", { name: "A5 (PF10) mV" });
  fireEvent.change(field, { target: { value: "1650" } });
  fireEvent.blur(field);
  expect(input.onAnalog).toHaveBeenCalledWith(26, 1650);
  expect(screen.queryByRole("switch")).toBeNull();
});

it("lists the pin functions and marks the one that firmware selected", () => {
  const pinFunctions = [["SPI0 RX", "UART0 TX", "SIO"]];
  const gpio = { pinCount: 30, outputLo: 0, outputEnableLo: 0, functions: [2] };
  render(<BoardArea board="pico" {...props} input={{ ...input, caps: { ...input.caps, pinFunctions } }} gpio={gpio} />);
  fireEvent.click(screen.getAllByRole("button", { name: /^GP0\b/ })[0]);
  expect(screen.getAllByRole("listitem").map(item => [item.textContent, item.getAttribute("aria-current")]))
    .toEqual([["SPI0 RX", null], ["UART0 TX", "true"], ["SIO", null]]);
  fireEvent.change(screen.getByLabelText("Pin"), { target: { value: "1" } });
  expect(screen.queryByRole("list", { name: "Pin functions" })).toBeNull();
});
