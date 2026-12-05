import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { AnalogInputPanel } from "./AnalogInputPanel";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

function open(container: HTMLElement) {
  const details = container.querySelector("details")!;
  details.open = true;
  fireEvent(details, new Event("toggle"));
}

it("mounts controls only while open and commits one value on release", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), analog: new Map([[0, 1650]]), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const view = render(<AnalogInputPanel board="pico" input={input} />);
  expect(screen.getByText("Analog inputs (1 set)")).toBeInTheDocument();
  expect(screen.queryByRole("slider")).toBeNull();
  open(view.container);
  const slider = screen.getByRole("slider", { name: "ADC0 (GP26) voltage" });
  fireEvent.change(slider, { target: { value: "2000" } });
  expect(onAnalog).not.toHaveBeenCalled();
  fireEvent.pointerUp(slider);
  expect(onAnalog).toHaveBeenCalledExactlyOnceWith(0, 2000);
  const number = screen.getByRole("spinbutton", { name: "ADC0 (GP26) mV" });
  fireEvent.change(number, { target: { value: "5000" } });
  fireEvent.blur(number);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 3300);
});

it("hides unsupported channels and disables controls with the pin reason", () => {
  const input = { enabled: false, disabledReason: "Load firmware to drive pins", driven: new Map(), onDrive: vi.fn(),
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0b11 } };
  const view = render(<AnalogInputPanel board="pico" input={input} />);
  open(view.container);
  expect(screen.getAllByRole("slider")).toHaveLength(2);
  expect(screen.getByText("Load firmware to drive pins")).toBeInTheDocument();
  expect(screen.getByRole("slider", { name: "ADC0 (GP26) voltage" })).toBeDisabled();
});

it("does not send zero when an untouched field loses focus", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const view = render(<AnalogInputPanel board="pico" input={input} />);
  open(view.container);
  fireEvent.blur(screen.getByRole("spinbutton", { name: "ADC0 (GP26) mV" }));
  expect(onAnalog).not.toHaveBeenCalled();
});
