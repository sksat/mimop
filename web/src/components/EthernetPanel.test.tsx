import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { EthernetPanel } from "./EthernetPanel";

const props = { board: "nucleo-h743zi2", plugged: false, pending: false, onCable: vi.fn(), onClear: vi.fn(),
  capture: { count: 201, dropped: 3, recent: [{ ns: 123456789n, source: 1 as const, data: new Uint8Array(60) }], frames: () => [] } };

it("waits for the applied cable and explains locks", () => {
  const { rerender } = render(<EthernetPanel {...props} />);
  fireEvent.click(screen.getByText("Ethernet"));
  fireEvent.click(screen.getByRole("button", { name: "Plug in cable" }));
  expect(props.onCable).toHaveBeenCalledWith(true);
  rerender(<EthernetPanel {...props} pending />);
  expect(screen.getByText("Plug in cable")).toBeDisabled();
  rerender(<EthernetPanel {...props} plugged disabledReason="Scenario running" />);
  expect(screen.getByText("Scenario running")).toBeVisible();
  expect(screen.getByText("Unplug cable")).toBeDisabled();
  expect(screen.getByText(/Cable plugged/)).toBeVisible();
});

it("shows virtual time, direction and dropped count", () => {
  render(<EthernetPanel {...props} />);
  fireEvent.click(screen.getByText("Ethernet"));
  for (const label of [/0.123456/, /to board/, /3 dropped/, /Download .pcap/]) expect(screen.getByText(label)).toBeVisible();
  fireEvent.click(screen.getByText("Clear"));
  expect(props.onClear).toHaveBeenCalledOnce();
});
