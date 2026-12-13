import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { NucleoF411reBoard } from "./NucleoF411re";
import { NUCLEO_MB1136_PINS } from "./pinTables";

const caps = { buttons: ["B1"], reset: true, gpioDriveLo: 0xffffffff, gpioDriveHi: 0xffffffff, adcChannels: 0, uartPorts: 1 };
function input(onButton = vi.fn(), enabled = true) {
  return { enabled, driven: new Map<number, "high" | "low">(), caps, onDrive: vi.fn(), onReset: vi.fn(), onButton };
}
it("renders Nucleo art, header order, badge, LED glow and high-bank GPIO", () => {
  const { container } = render(<NucleoF411reBoard ledOn gpio={{ pinCount: 64, outputLo: 0, outputEnableLo: 0, outputHi: 1 << 7, outputEnableHi: 1 << 7 }} input={input()} />);
  expect(container.querySelector('[data-board-art="nucleo-f411re"]')).not.toBeNull();
  expect(container.querySelector('.pico-board-svg')?.textContent).toContain("NUCLEO-F411RE");
  expect(container.querySelector('.board-badge')?.textContent).toBe("ST Nucleo-F411RE");
  expect(Array.from(container.querySelectorAll('[data-pin-label]')).map((x) => x.getAttribute('data-pin-label'))).toEqual([...NUCLEO_MB1136_PINS.leftPins, ...NUCLEO_MB1136_PINS.rightPins].map((p) => p.label));
  expect(container.querySelector('.led-status-text')?.textContent).toContain('LD2: ON');
  expect(container.querySelector('.nucleo-ld2')?.getAttribute('style')).toContain('fill:#a8ff78');
  expect(container.querySelector('.nucleo-ld2')?.getAttribute('style')).toContain('drop-shadow');
  expect(container.querySelector('[data-pin-label="D9"]')?.getAttribute('data-gpio-active')).toBe('true');
});
it("shows applied ADC badges on the six Arduino header pins", () => {
  const analogByPin = new Map([[0, 1000], [1, 1100], [4, 1200], [16, 1300], [33, 1400], [32, 1500]]);
  const { container } = render(<NucleoF411reBoard ledOn={false} input={{ ...input(), analogByPin }} />);
  for (const [label, millivolts] of [["A0", 1000], ["A1", 1100], ["A2", 1200], ["A3", 1300], ["A4", 1400], ["A5", 1500]] as const) {
    expect(container.querySelector(`[data-pin-label="${label}"] .board-adc-badge`)?.textContent).toBe(`${(millivolts / 1000).toFixed(3)}V`);
  }
});
it("maps right labels to CN5 and CN9 physical pins", () => {
  expect(NUCLEO_MB1136_PINS.rightPins.map(({ label, pin }) => [label, pin])).toEqual([
    ["D15", 10], ["D14", 9], ["AVDD", 8], ["GND", 7],
    ["D13", 6], ["D12", 5], ["D11", 4], ["D10", 3], ["D9", 2], ["D8", 1],
    ["D7", 8], ["D6", 7], ["D5", 6], ["D4", 5], ["D3", 4], ["D2", 3],
    ["D1 (NC)", 2], ["D0 (NC)", 1],
  ]);
  expect(NUCLEO_MB1136_PINS.rightPins.filter(({ label }) => label.includes("NC")).every(({ gpio }) => gpio === undefined)).toBe(true);
});
it("cycles a header pin through high, low, and release", () => {
  const onDrive = vi.fn();
  const props = { ...input(), onDrive };
  const { container, rerender } = render(<NucleoF411reBoard ledOn={false} input={props} />);
  const d9 = container.querySelector('[data-pin-label="D9"]')!;
  fireEvent.click(d9);
  rerender(<NucleoF411reBoard ledOn={false} input={{ ...props, driven: new Map([[39, "high" as const]]) }} />);
  fireEvent.click(d9);
  rerender(<NucleoF411reBoard ledOn={false} input={{ ...props, driven: new Map([[39, "low" as const]]) }} />);
  fireEvent.click(d9);
  expect(onDrive.mock.calls).toEqual([[39, "high"], [39, "low"], [39, "release"]]);
});
it("B1 is momentary and disappears without capability", () => {
  const onButton = vi.fn();
  const props = input(onButton);
  const { rerender } = render(<NucleoF411reBoard ledOn={false} input={props} />);
  const button = screen.getByRole('button', { name: 'B1 (user button)' });
  fireEvent.pointerDown(button);
  fireEvent.pointerUp(button);
  fireEvent.keyDown(button, { key: 'Enter' });
  fireEvent.keyUp(button, { key: 'Enter' });
  fireEvent.pointerDown(button);
  rerender(<NucleoF411reBoard ledOn={false} input={{ ...props, enabled: false }} />);
  expect(onButton.mock.calls).toEqual([['B1', true], ['B1', false], ['B1', true], ['B1', false], ['B1', true], ['B1', false]]);
  rerender(<NucleoF411reBoard ledOn={false} input={{ ...props, caps: { ...caps, buttons: [] } }} />);
  expect(screen.queryByRole('button', { name: 'B1 (user button)' })).toBeNull();
});
