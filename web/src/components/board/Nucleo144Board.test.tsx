import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Nucleo144Board } from "./Nucleo144Board";

it("renders independent indicators, both header sets and momentary B1", () => {
  const input = {
    enabled: true, driven: new Map(), onButton: vi.fn(), onReset: vi.fn(), onDrive: vi.fn(),
    caps: { buttons: ["B1"], ethernet: false, reset: true, gpioDriveLo: -1, gpioDriveHi: -1, adcChannels: 0, uartPorts: 1 },
  };
  const { container, rerender } = render(<Nucleo144Board ledMask={2} input={input} />);
  const labels = () => container.querySelectorAll("[data-pin-label]");
  expect(labels()).toHaveLength(100);
  expect(container.querySelector('[data-pin-label="D11/PB5"] title')?.textContent).toContain("CN7 pin 14");
  fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
  expect(container.querySelector(".pico-board-svg-wrapper")).toHaveClass("nucleo-zoom");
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
  expect(input.onDrive.mock.calls).toEqual([[21, "high"], [63, "high"], [57, "high"]]);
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
