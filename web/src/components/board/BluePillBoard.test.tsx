import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { BluePillBoard } from "./BluePillBoard";

it("uses the logical LED state even when PC13 is low and exposes only RESET", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onReset: vi.fn(),
    caps: { buttons: [], ethernet: false, reset: true, gpioDriveLo: -1, gpioDriveHi: 0x3e000, adcChannels: 0x3ff, uartPorts: 7 } };
  const { container, rerender } = render(<BluePillBoard ledOn input={input} />);
  expect(container.querySelector(".blue-pill-led")?.getAttribute("style")).toContain("drop-shadow");
  expect(container.querySelector(".led-status-text")).toHaveTextContent("PC13: ON");
  expect(screen.queryByRole("button", { name: /user button/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "RESET" }));
  expect(input.onReset).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: /^C13:/ }));
  expect(input.onDrive).toHaveBeenCalledWith(45, "high");
  fireEvent.click(screen.getByRole("button", { name: /^IO:/ }));
  expect(input.onDrive).toHaveBeenCalledWith(13, "high");
  rerender(<BluePillBoard ledOn={false} />);
  expect(container.querySelector(".blue-pill-led")).not.toHaveAttribute("style");
  expect(screen.queryByRole("button", { name: "RESET" })).toBeNull();
});
