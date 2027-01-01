import { render, fireEvent } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Board, BoardPicture, parseBoardView } from "@sksat/mimop-component-view";
import panel from "./panel.fixture.json";

it("renders isolated images and interactive headers", () => {
  const data = "data:image/svg+xml;base64," + btoa('<svg onload="alert(1)"><script/></svg>');
  const view = parseBoardView({ ...panel, background: { kind: "image", data } });
  const onPin = vi.fn();
  const ui = render(
    <>
      <Board view={view} input={{ enabled: true, onPin }} />
      <BoardPicture view={view} />
    </>,
  );
  fireEvent.keyDown(ui.getByRole("button", { name: /PA1:/ }), { key: "Enter" });
  expect(onPin.mock.calls[0][0]).toBe(1);
  expect(ui.container.querySelector("script")).toBeNull();
  expect(ui.container.querySelector("img")?.src).toBe(data);
  for (const patch of [
    { version: 2 },
    { extra: true },
    { pins: [{ ...panel.pins[0], gpio: 128 }] },
    { background: { kind: "image", data: "data:image/png;base64,AA=A" } },
    { size: { width: NaN, height: 15 } },
    { background: { kind: "image", data: "https://example.org" } },
    { pins: [panel.pins[0], panel.pins[0]] },
  ])
    expect(() => parseBoardView({ ...panel, ...patch })).toThrow();
});

it("exposes named LEDs to screen readers", () => {
  const view = parseBoardView({
    ...panel,
    leds: panel.leds.map(led => ({ ...led, name: "LD1 green" })),
  });
  const ui = render(<Board view={view} state={{ ledOn: true }} />);
  expect(ui.getByRole("img", { name: "LD1 green on" })).toBeInTheDocument();
});

it("distinguishes pin 64 from pins zero and 32", async () => {
  const { readPinState } = await import("@sksat/mimop-component-view/data");
  const gpio = { pinCount: 114, outputLo: 0, outputEnableLo: 0, upper: [1, 2], upperEnable: [1, 2] };
  for (const pin of [0, 32, 63, 64, 97]) expect(readPinState(gpio, pin).out).toBe(pin === 64 || pin === 97);
});

it("anchors components and activates supported connectors from the keyboard", () => {
  const view = parseBoardView({
    ...panel,
    connectors: ["usb", "rj45"].map((kind, i) => ({
      kind,
      at: { x: 10, y: 15 + i * 6 },
      size: { width: 10, height: 5 },
    })),
  });
  const onUsbCable = vi.fn(),
    open = vi.fn(),
    onButton = vi.fn();
  const ui = render(
    <Board
      view={view}
      state={{ ledOn: true }}
      input={{ enabled: true, onUsbCable, onButton, buttons: ["B1"] }}
      jack={{ open, plugged: false, mbps: 0, frames: 0 }}
      marks={new Map([["PA1", { pin: "PA1", linked: true, signal: "PIN" }]])}
    />,
  );
  expect(ui.container.querySelector('[data-wire="PA1"]')).toHaveAttribute("data-y", "0");
  expect(ui.container.querySelector('[data-led="0"]')).toHaveAttribute("data-on", "true");
  fireEvent.keyDown(ui.getByRole("button", { name: "USB cable" }), { key: "Enter" });
  fireEvent.keyDown(ui.getByRole("button", { name: "Ethernet" }), { key: " " });
  fireEvent.click(ui.getByRole("button", { name: /B1/ }));
  expect(onUsbCable).toHaveBeenCalledWith(true);
  expect(open).toHaveBeenCalledOnce();
  expect(onButton.mock.calls).toEqual([
    ["B1", true],
    ["B1", false],
  ]);
});
