import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { EthernetPanel } from "./EthernetPanel";

const props = { board: "nucleo-h743zi2", plugged: false, pending: false, onCable: vi.fn(), onClear: vi.fn(),
  capture: { count: 201, dropped: 3, recent: [{ ns: 123456789n, source: 1 as const, data: new Uint8Array(60) }], frames: () => [] } };

it("waits for the applied cable and explains locks", () => {
  const { rerender } = render(<EthernetPanel {...props} />);
  fireEvent.click(screen.getByText("Ethernet"));
  const cable = screen.getByRole("button", { name: "Plug in cable" });
  cable.focus();
  fireEvent.click(cable);
  expect(props.onCable).toHaveBeenCalledWith(true);
  rerender(<EthernetPanel {...props} pending />);
  expect(screen.getByText("Plug in cable")).toBeEnabled();
  expect(cable).toHaveAttribute("aria-busy", "true");
  expect(cable).toHaveFocus();
  expect(screen.queryByText("Waiting for the emulator")).toBeNull();
  rerender(<EthernetPanel {...props} plugged />);
  expect(screen.getByText("Unplug cable")).toHaveFocus();
  expect(cable).not.toHaveAttribute("aria-busy", "true");
  rerender(<EthernetPanel {...props} plugged disabledReason="Scenario running" />);
  expect(screen.getByText("Scenario running")).toBeVisible();
  expect(screen.getByText("Unplug cable")).toBeDisabled();
  expect(screen.getByText(/Cable plugged/)).toBeVisible();
});

it("shows virtual time, direction and dropped count", async () => {
  const { rerender } = render(<EthernetPanel {...props} />);
  fireEvent.click(screen.getByText("Ethernet"));
  await screen.findByRole("table");
  for (const label of [/0.123456/, /to board/, /3 dropped/, /Download .pcap/]) expect(screen.getByText(label)).toBeVisible();
  const clear = screen.getByText("Clear");
  clear.focus();
  fireEvent.click(clear);
  expect(props.onClear).toHaveBeenCalledOnce();
  rerender(<EthernetPanel {...props} capture={{ ...props.capture, count: 0, recent: [] }} />);
  expect(clear).toBeEnabled();
  expect(clear).toHaveFocus();
});

it("mounts newest first with stable rows and MAC addresses only while open", async () => {
  const { rerender } = render(<EthernetPanel {...props} />);
  expect(screen.queryByRole("table", { hidden: true })).toBeNull();
  fireEvent.click(screen.getByText("Ethernet"));
  await screen.findByRole("table");
  const old = screen.getAllByRole("row")[1];
  const data = Uint8Array.of(255,255,255,255,255,255,2,0,0,0,10,254,8,6);
  const frame = { ns: 200000000n, source: 0 as const, data };
  const recent = [...props.capture.recent, frame, { ...frame, data: data.slice(0, 13) }];
  rerender(<EthernetPanel {...props} capture={{ ...props.capture, recent, count: 203 }} />);
  const rows = screen.getAllByRole("row");
  expect(rows[3]).toBe(old);
  expect(Array.from(rows[2].children, c => c.textContent)).toEqual(
    ["0.200000", "from board", "02:00:00:00:0a:fe", "broadcast", "14", "ARP"]);
  expect(Array.from(rows[1].children, c => c.textContent).slice(2, 4)).toEqual(["—", "—"]);
  fireEvent.click(screen.getByText("Ethernet"));
  await vi.waitFor(() => expect(screen.queryByRole("table", { hidden: true })).toBeNull());
});
