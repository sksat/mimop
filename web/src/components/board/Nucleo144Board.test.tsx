import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Nucleo144Board } from "./Nucleo144Board";

it("renders independent indicators, both header sets and momentary B1", () => {
  const input = {
    enabled: true, driven: new Map(), onButton: vi.fn(), onReset: vi.fn(), onOpen: vi.fn(), onDrive: vi.fn(),
    caps: { buttons: ["B1"], ethernet: false, reset: true, gpioDriveLo: -1, gpioDriveHi: -1, adcChannels: 0, uartPorts: 1 },
  };
  const { container, rerender } = render(<Nucleo144Board ledMask={2} input={input} />);
  const labels = () => container.querySelectorAll("[data-pin-label]");
  expect(labels()).toHaveLength(100);
  expect(container.querySelector('[data-pin-label="D11/PB5"] title')?.textContent).toContain("CN7 pin 14");
  expect(container.textContent).toContain("STM32H743ZI");
  expect(container.textContent).toContain("LD2: ON");
  expect(container.textContent).toContain("LD1: OFF");
  expect(container.querySelector('[data-led="LD2"]')).toHaveAttribute("data-on", "true");
  fireEvent.click(screen.getByRole("button", { name: /D11.*PB5/ }));
  fireEvent.keyDown(screen.getByRole("button", { name: /D9.*PD15/ }), { key: "Enter" });
  const disabled = container.querySelector('[data-pin-label="D6/PE9"]')!;
  expect(disabled.querySelector("title")?.textContent).toContain("PA–PD");
  expect(disabled).not.toHaveAttribute("role");
  fireEvent.click(disabled);
  fireEvent.click(screen.getByRole("button", { name: /Show morpho/i }));
  expect(labels()).toHaveLength(140);
  expect(container.querySelector('[data-pin-label="PE1"] title')?.textContent).toContain("CN11 pin 61");
  fireEvent.click(container.querySelector('[data-pin-label="PC13"]')!);
  fireEvent.click(screen.getByRole("button", { name: /PD9:/ }));
  expect(input.onOpen.mock.calls.map(call => call[0])).toEqual([21, 63, 57]);
  const b1 = screen.getByRole("button", { name: "B1 (user button)" });
  fireEvent.pointerDown(b1);
  fireEvent.pointerUp(b1);
  expect(input.onButton.mock.calls).toEqual([["B1", true], ["B1", false]]);
  fireEvent.click(screen.getByRole("button", { name: "RESET" }));
  expect(input.onReset).toHaveBeenCalledOnce();
  rerender(<Nucleo144Board ledMask={5} input={input} />);
  expect(container.textContent).toContain("LD3: ON");
  expect(container.textContent).toContain("LD2: OFF");
});

it.each(["Zio", "morpho"])("keeps the %s names off the pins", (view) => {
  const { container } = render(<Nucleo144Board />);
  if (view === "morpho") fireEvent.click(screen.getByRole("button", { name: "Show morpho" }));
  const pinX = view === "morpho" ? { CN11: 3.3, CN12: 64.2 } : { CN8: 10.9, CN9: 10.9, CN7: 56.6, CN10: 56.6 };
  for (const [name, x] of Object.entries(pinX)) {
    const boxes = container.querySelectorAll(`[data-connector="${name}"] [data-pin-label] > rect:first-of-type`);
    expect(boxes.length).toBeGreaterThan(0);
    boxes.forEach((box, i) => {
      const left = (Number(box.getAttribute("x")) - 7) / 7.8;
      const right = left + Number(box.getAttribute("width")) / 7.8;
      if (i % 2 === 0) expect(right).toBeLessThan(x - 1.27);
      else expect(left).toBeGreaterThan(x + 2.54 + 1.27);
    });
  }
});

it("shows analog voltages without exposing PF10 as digital GPIO", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onButton: vi.fn(), onReset: vi.fn(),
    analogByPin: new Map([[3, 825], [90, 1650]]) };
  const { container } = render(<Nucleo144Board input={input} />);
  const pf = container.querySelector('[data-pin-label="A5/PF10"]')!;
  expect(pf).not.toHaveAttribute("role");
  expect(pf.querySelector(".board-adc-badge")).toHaveTextContent("1.65 V");
  expect(container.querySelector('[data-pin-label="A0/PA3"] .board-adc-badge')).toHaveTextContent("0.825 V");
  fireEvent.click(screen.getByRole("button", { name: /Show morpho/i }));
  expect(container.querySelector('[data-pin-label="PF10"] .board-adc-badge')).toHaveTextContent("1.65 V");
});

it("targets USER USB at the lower edge and leaves ST-LINK inert", () => {
  const input = { enabled:true, driven:new Map(), onDrive:vi.fn(), onUsbCable:vi.fn(),
    caps:{usb:true,buttons:[],ethernet:true,reset:true,gpioDriveLo:0,gpioDriveHi:0,adcChannels:0,uartPorts:1} };
  render(<Nucleo144Board input={input} />);
  expect(screen.getByRole("button", {name:"Connect USB"}).getAttribute("transform")).toContain("rotate(180)");
});
