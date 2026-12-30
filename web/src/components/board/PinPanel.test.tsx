import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { BoardArea } from "../../workbench/BoardArea";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog: vi.fn(),
  caps: { ...EMPTY_INPUT_CAPABILITIES, gpioDriveLo: -1, gpioDriveHi: -1, adcChannels: 15 } };
const props = { input, specs: [], devices: [], gpio: undefined, ledOn: false, ledRgb: undefined };

it("opens without driving and restores focus after switching pins", () => {
  render(<BoardArea board="pico" {...props} />);
  fireEvent.click(screen.getByRole("button", { name: /^GP16:/ }));
  expect(screen.getByText("pin 21")).toBeVisible();
  expect(input.onDrive).not.toHaveBeenCalled();
  const gp = screen.getByRole("button", { name: /^GP26:/ });
  fireEvent.click(gp);
  for (const level of ["High", "Low", "Release"]) {
    fireEvent.click(screen.getByRole("button", { name: level }));
    expect(input.onDrive).toHaveBeenLastCalledWith(26, level.toLowerCase());
  }
  expect(screen.getByRole("slider")).toHaveAccessibleName("ADC0 (GP26) voltage");
  fireEvent.change(screen.getByLabelText("Pin"), { target: { value: "29" } });
  expect(screen.getByRole("slider")).toHaveAccessibleName("ADC3 (VSYS/3) voltage");
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(gp).toHaveFocus();
});

it("puts wired controls behind Drive by hand and excludes B1", () => {
  render(<BoardArea board="nucleo-f411re" {...props} specs={["24c02@0x50,scl=PB8,sda=PB9"]} />);
  fireEvent.click(screen.getAllByRole("button", { name: /PB8/ })[0]);
  expect(screen.getByText(/Wired to 24C02/)).toBeVisible();
  expect(screen.queryByRole("option", { name: /^(B1|PC13)$/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Drive by hand" }));
  expect(screen.getByRole("button", { name: "Release" })).toBeVisible();
  fireEvent.click(document.body);
  expect(screen.queryByRole("dialog")).toBeNull();
});
