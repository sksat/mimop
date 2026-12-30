import { BoardArea } from "../workbench/BoardArea";
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { EthernetPanel } from "./EthernetPanel";

const props = { board: "nucleo-h743zi2", plugged: false, pending: false, onCable: vi.fn(), onClear: vi.fn(),
  capture: { count: 201, dropped: 3, recent: [{ ns: 123456789n, source: 1 as const, data: new Uint8Array(60) }], frames: () => [] } };

it("waits for the applied cable and explains locks", () => {
  const { rerender } = render(<EthernetPanel {...props} />);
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

it("mounts newest first with stable rows and MAC addresses while updating", async () => {
  const { rerender } = render(<EthernetPanel {...props} />);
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
});

it.each(["nucleo-h743zi2", "nucleo-h753zi"] as const)("opens Ethernet only from the jack on %s", board => {
  const area = { specs: [], componentStatus: [], gpio: undefined, ledOn: false, ledRgb: undefined };
  const view = (linkMbps: number, plugged = true, count = 201) =>
    <BoardArea {...area} board={board} ethernet={{ ...props, plugged, linkMbps, capture: { ...props.capture, count, dropped: count ? 3 : 0 } }} />;
  const { rerender } = render(view(0, false));
  const jack = screen.getByRole("button", { name: "Ethernet connector, link down" });
  expect(jack.querySelector(".ethernet-plug")).toBeNull();
  for (const key of ["Enter", " ", "click"]) {
    if (key === "click") fireEvent.click(jack);
    else fireEvent.keyDown(jack, { key });
    expect(screen.getByRole("dialog", { name: "Ethernet" })).toHaveFocus();
    expect(screen.getByText("Plug in cable")).toBeVisible();
    if (key === "click") fireEvent.click(document.body);
    else fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("table")).toBeNull();
    expect(jack).toHaveFocus();
  }
  rerender(view(0));
  expect(jack.querySelector(".ethernet-plug")).toBeInTheDocument();
  const lights = () => Array.from(jack.querySelectorAll("[data-lit]"), el => el.getAttribute("data-lit"));
  expect(lights()).toEqual(["false", "false"]);
  rerender(view(10));
  expect(lights()).toEqual(["true", "false"]);
  rerender(view(100));
  expect(lights()).toEqual(["true", "true"]);
  expect(jack).toHaveAccessibleName("Ethernet connector, link up at 100 Mbps");
  expect(jack.querySelector(".ethernet-activity")).toBeNull();
  rerender(view(100, true, 202));
  expect(jack.querySelector(".ethernet-activity")).toBeInTheDocument();
  rerender(view(100, true, 0));
  expect(jack.querySelector(".ethernet-activity")).toBeNull();
  rerender(<BoardArea {...area} board="pico" />);
  expect(screen.queryByRole("button", { name: /Ethernet/ })).toBeNull();
});
