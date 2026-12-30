import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { AnalogRow } from "./AnalogRow";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

it("commits one value on release", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), analog: new Map([[0, 1650]]), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const view = render(<AnalogRow channel={0} board="pico" input={input} />);
  const slider = screen.getByRole("slider", { name: "ADC0 (GP26) voltage" });
  fireEvent.input(slider, { target: { value: "2000" } });
  expect(onAnalog).not.toHaveBeenCalled();
  fireEvent.pointerUp(slider);
  fireEvent(slider, new Event("change", { bubbles: true }));
  expect(onAnalog).toHaveBeenCalledExactlyOnceWith(0, 2000);
  view.rerender(<AnalogRow channel={0} board="pico" input={{ ...input, pendingAnalog: new Map([[0, 2000]]) }} />);
  expect(slider).toHaveAttribute("aria-valuetext", "2.000 V");
  const number = screen.getByRole("spinbutton", { name: "ADC0 (GP26) mV" });
  fireEvent.change(number, { target: { value: "5000" } });
  fireEvent.blur(number);
  expect(onAnalog).toHaveBeenCalledTimes(1);
  view.rerender(<AnalogRow channel={0} board="pico" input={{ ...input, analog: new Map([[0, 2000]]) }} />);
  fireEvent.change(number, { target: { value: "5000" } });
  fireEvent.blur(number);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 3300);
});

it("commits keyboard change and pointer cancellation once, and keeps the pending value", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), analog: new Map([[0, 1000]]), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const view = render(<AnalogRow channel={0} board="pico" input={input} />);
  const slider = screen.getByRole("slider");
  fireEvent.keyDown(slider, { key: "ArrowRight" });
  fireEvent.input(slider, { target: { value: "1100" } });
  fireEvent.keyUp(slider, { key: "ArrowRight" });
  fireEvent(slider, new Event("change", { bubbles: true }));
  expect(onAnalog).toHaveBeenCalledExactlyOnceWith(0, 1100);
  view.rerender(<AnalogRow channel={0} board="pico" input={{ ...input, pendingAnalog: new Map([[0, 1100]]) }} />);
  expect(slider).toHaveValue("1100");
  expect(slider.closest(".analog-input-row")).toHaveAttribute("aria-busy", "true");
  fireEvent.input(slider, { target: { value: "1200" } });
  fireEvent.pointerCancel(slider);
  expect(onAnalog).toHaveBeenCalledTimes(1);
  view.rerender(<AnalogRow channel={0} board="pico" input={{ ...input, analog: new Map([[0, 1100]]), pendingAnalog: new Map() }} />);
  fireEvent.input(slider, { target: { value: "1300" } });
  fireEvent.pointerCancel(slider);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 1300);
  view.rerender(<AnalogRow channel={0} board="pico" input={{ ...input, analog: new Map([[0, 1300]]), pendingAnalog: new Map() }} />);
  fireEvent.input(slider, { target: { value: "1400" } });
  fireEvent.blur(slider);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 1400);
});

it("does not send zero when an untouched field loses focus", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  render(<AnalogRow channel={0} board="pico" input={input} />);
  fireEvent.blur(screen.getByRole("spinbutton", { name: "ADC0 (GP26) mV" }));
  expect(onAnalog).not.toHaveBeenCalled();
});

