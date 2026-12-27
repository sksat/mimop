import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { PinInputList } from "./PinInputList";

// jsdom does not toggle <details> on a summary click, so open it as the browser would.
function openList(container: HTMLElement) {
  const details = container.querySelector("details")!;
  details.open = true;
  fireEvent(details, new Event("toggle"));
}

it("keeps the pin buttons out of the DOM while collapsed", () => {
  const input = { enabled: true, driven: new Map<number, "high" | "low">(), onDrive: vi.fn(), caps: { gpioDriveLo: 1 << 3, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true } };
  const { container } = render(<PinInputList board="pico" input={input} />);
  expect(screen.queryByRole("button", { name: /GP3:/ })).toBeNull();
  openList(container);
  expect(screen.getByRole("button", { name: /GP3:/ })).toBeTruthy();
});

it.each(["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi"] as const)("keeps the Nucleo B1 pin out of the drive list on %s", (board) => {
  const input = { enabled: true, driven: new Map<number, "high" | "low">(), onDrive: vi.fn(), caps: { gpioDriveLo: -1, gpioDriveHi: -1, buttons: ["B1"], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true } };
  const { container } = render(<PinInputList board={board} input={input} />);
  openList(container);
  expect(screen.queryByRole("button", { name: /^(B1|PC13):/ })).toBeNull();
  expect(screen.getByRole("button", { name: /D13:/ })).toBeTruthy();
  expect(screen.getByRole("button", { name: /PA11:/ })).toBeTruthy();
});

it("offers labeled pin controls and keeps pending drives locked", () => {
  const onDrive = vi.fn();
  const input = { enabled: true, driven: new Map<number, "high" | "low">(), pending: new Map<number, "high" | "low" | "release">(), onDrive, caps: { gpioDriveLo: 1 << 3, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true } };
  const view = render(<PinInputList board="pico" input={input} />);
  openList(view.container);
  fireEvent.click(screen.getByRole("button", { name: /GP3: released/ }));
  input.pending.set(3, "high");
  view.rerender(<PinInputList board="pico" input={input} />);
  fireEvent.click(screen.getByRole("button", { name: /GP3: released/ }));
  expect(onDrive).toHaveBeenCalledTimes(1);
  input.pending.clear();
  input.driven.set(3, "high");
  view.rerender(<PinInputList board="pico" input={input} />);
  expect(screen.getByText("Drive pins (1 held)")).toBeTruthy();
  expect(screen.getByRole("button", { name: /GP3: driven high/ }).textContent).toBe("GP3 · H");
});

it("shows one reason and disables every pin when inputs are locked", () => {
  const input = { enabled: false, disabledReason: "Pins are locked while a scenario runs", driven: new Map<number, "high" | "low">(), onDrive: vi.fn(), caps: { gpioDriveLo: (1 << 2) | (1 << 3), gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true } };
  const { container } = render(<PinInputList board="pico" input={input} />);
  openList(container);
  expect(screen.getAllByText("Pins are locked while a scenario runs")).toHaveLength(1);
  expect(screen.getByRole("button", { name: /GP2:/ })).toBeDisabled();
  expect(screen.getByRole("button", { name: /GP3:/ })).toBeDisabled();
});

it("keeps Blue Pill B1, C13 and crystal pads available", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), caps: { gpioDriveLo: -1, gpioDriveHi: 0x3e000, buttons: [], adcChannels: 0x3ff, uartPorts: 7, ethernet: false, reset: true } };
  openList(render(<PinInputList board="blue-pill" input={input} />).container);
  expect(screen.getAllByRole("button")).toHaveLength(37);
  expect(screen.getAllByRole("button", { name: /^(B1|C13|PD0 \(OSC_IN\)|PD1 \(OSC_OUT\)):/ })).toHaveLength(4);
});
