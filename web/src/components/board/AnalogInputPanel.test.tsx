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
  fireEvent.input(slider, { target: { value: "2000" } });
  expect(onAnalog).not.toHaveBeenCalled();
  fireEvent.pointerUp(slider);
  fireEvent(slider, new Event("change", { bubbles: true }));
  expect(onAnalog).toHaveBeenCalledExactlyOnceWith(0, 2000);
  view.rerender(<AnalogInputPanel board="pico" input={{ ...input, pendingAnalog: new Map([[0, 2000]]) }} />);
  expect(slider).toHaveAttribute("aria-valuetext", "2.000 V");
  const number = screen.getByRole("spinbutton", { name: "ADC0 (GP26) mV" });
  fireEvent.change(number, { target: { value: "5000" } });
  fireEvent.blur(number);
  expect(onAnalog).toHaveBeenCalledTimes(1);
  view.rerender(<AnalogInputPanel board="pico" input={{ ...input, analog: new Map([[0, 2000]]) }} />);
  fireEvent.change(number, { target: { value: "5000" } });
  fireEvent.blur(number);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 3300);
});

it("commits keyboard change and pointer cancellation once, and keeps the pending value", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), analog: new Map([[0, 1000]]), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const view = render(<AnalogInputPanel board="pico" input={input} />);
  open(view.container);
  const slider = screen.getByRole("slider");
  fireEvent.keyDown(slider, { key: "ArrowRight" });
  fireEvent.input(slider, { target: { value: "1100" } });
  fireEvent.keyUp(slider, { key: "ArrowRight" });
  fireEvent(slider, new Event("change", { bubbles: true }));
  expect(onAnalog).toHaveBeenCalledExactlyOnceWith(0, 1100);
  view.rerender(<AnalogInputPanel board="pico" input={{ ...input, pendingAnalog: new Map([[0, 1100]]) }} />);
  expect(slider).toHaveValue("1100");
  expect(slider.closest(".analog-input-row")).toHaveAttribute("aria-busy", "true");
  fireEvent.input(slider, { target: { value: "1200" } });
  fireEvent.pointerCancel(slider);
  expect(onAnalog).toHaveBeenCalledTimes(1);
  view.rerender(<AnalogInputPanel board="pico" input={{ ...input, analog: new Map([[0, 1100]]), pendingAnalog: new Map() }} />);
  fireEvent.input(slider, { target: { value: "1300" } });
  fireEvent.pointerCancel(slider);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 1300);
  view.rerender(<AnalogInputPanel board="pico" input={{ ...input, analog: new Map([[0, 1300]]), pendingAnalog: new Map() }} />);
  fireEvent.input(slider, { target: { value: "1400" } });
  fireEvent.blur(slider);
  expect(onAnalog).toHaveBeenLastCalledWith(0, 1400);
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

it("shows Nucleo Arduino inputs first and discloses the ten remaining channels", () => {
  const onAnalog = vi.fn();
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog,
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0xffff } };
  const view = render(<AnalogInputPanel board="nucleo-f411re" input={input} />);
  open(view.container);
  expect(screen.getAllByRole("slider").map((slider) => slider.getAttribute("aria-label"))).toEqual([
    "A0 (PA0) voltage", "A1 (PA1) voltage", "A2 (PA4) voltage",
    "A3 (PB0) voltage", "A4 (PC1) voltage", "A5 (PC0) voltage",
  ]);
  const more = screen.getByText("More channels (10)").closest("details")!;
  more.open = true;
  fireEvent(more, new Event("toggle"));
  expect(screen.getAllByRole("slider").map((slider) => slider.getAttribute("aria-label"))).toEqual([
    "A0 (PA0) voltage", "A1 (PA1) voltage", "A2 (PA4) voltage",
    "A3 (PB0) voltage", "A4 (PC1) voltage", "A5 (PC0) voltage",
    "ADC1_IN2 (PA2) voltage", "ADC1_IN3 (PA3) voltage", "ADC1_IN5 (PA5) voltage",
    "ADC1_IN6 (PA6) voltage", "ADC1_IN7 (PA7) voltage", "ADC1_IN9 (PB1) voltage",
    "ADC1_IN12 (PC2) voltage", "ADC1_IN13 (PC3) voltage", "ADC1_IN14 (PC4) voltage", "ADC1_IN15 (PC5) voltage",
  ]);
  fireEvent.change(screen.getByRole("spinbutton", { name: "A4 (PC1) mV" }), { target: { value: "4200" } });
  fireEvent.blur(screen.getByRole("spinbutton", { name: "A4 (PC1) mV" }));
  expect(onAnalog).toHaveBeenCalledExactlyOnceWith(11, 3300);
});

it("groups the G071 external channels by Arduino header membership", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog: vi.fn(),
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0x7_8fff } };
  const view = render(<AnalogInputPanel board="nucleo-g071rb" input={input} />);
  open(view.container);
  const labels = () => screen.getAllByRole("slider").map((slider) => slider.getAttribute("aria-label"));
  const header = [
    "A0 (PA0) voltage", "A1 (PA1) voltage", "A2 (PA4) voltage",
    "A3 (PB1) voltage", "A4 (PB11) voltage", "A5 (PB12) voltage",
  ];
  expect(labels()).toEqual(header);
  const more = screen.getByText("More channels (10)").closest("details")!;
  more.open = true;
  fireEvent(more, new Event("toggle"));
  expect(labels()).toEqual([
    ...header, "ADC1_IN2 (PA2) voltage", "ADC1_IN3 (PA3) voltage", "ADC1_IN5 (PA5) voltage",
    "ADC1_IN6 (PA6) voltage", "ADC1_IN7 (PA7) voltage", "ADC1_IN8 (PB0) voltage",
    "ADC1_IN10 (PB2) voltage", "ADC1_IN11 (PB10) voltage", "ADC1_IN17 (PC4) voltage", "ADC1_IN18 (PC5) voltage",
  ]);
});

it("shows all ten Blue Pill header channels in ADC order", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog: vi.fn(),
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0x3ff } };
  open(render(<AnalogInputPanel board="blue-pill" input={input} />).container);
  expect(screen.getAllByRole("slider").map(s => s.getAttribute("aria-label")))
    .toEqual(["PA0", "PA1", "PA2", "PA3", "PA4", "PA5", "PA6", "PA7", "PB0", "PB1"]
      .map((pin, i) => `ADC1_IN${i} (${pin}) voltage`));
});

it("drives L476 A4 on ADC channel 2", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog: vi.fn(),
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0x1_fffe } };
  const view = render(<AnalogInputPanel board="nucleo-l476rg" input={input} />);
  open(view.container);
  const a4 = screen.getByRole("spinbutton", { name: "A4 (PC1) mV" });
  fireEvent.change(a4, { target: { value: "1400" } });
  fireEvent.blur(a4);
  expect(input.onAnalog).toHaveBeenCalledWith(2, 1400);
});

it("groups the six MB1364 Arduino pins and drives the highest ADC bit", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onAnalog: vi.fn(),
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 0xffcffffc } };
  open(render(<AnalogInputPanel board="nucleo-h753zi" input={input} />).container);
  expect(screen.getAllByRole("slider").map(s => s.getAttribute("aria-label")))
    .toEqual(["PA3", "PC0", "PC3", "PB1", "PC2", "PF10"].map((pin, i) => `A${i} (${pin}) voltage`));
  const more = screen.getByText("More channels (22)").closest("details")!;
  more.open = true;
  fireEvent(more, new Event("toggle"));
  const pf14 = screen.getByRole("spinbutton", { name: "ADC2_INP6 (PF14) mV" });
  fireEvent.change(pf14, { target: { value: "1650" } });
  fireEvent.blur(pf14);
  expect(input.onAnalog).toHaveBeenCalledWith(31, 1650);
});
