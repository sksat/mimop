import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { BOARD_ART_BUTTONS } from "../../boards";
import { devicePins, headerSignal, type BusDeviceInfo } from "../../devices/busDevices";
import type { Board } from "../../wasm";
import type { GpioSnapshot } from "../../worker/protocol";
import { adcChannelGpio, adcChannelLabel, adcChannels } from "./adcInput";
import { AnalogRow } from "./AnalogRow";
import { readPinState } from "./pinState";
import { pinEnabled, type BoardInputProps } from "./pinInput";
import { pinLabel } from "./pinLabel";

export interface Selection { pin: number; label: string; anchor: SVGGElement }

function pinOptions(board: Board, input: BoardInputProps, channels: number[]) {
  const options = new Map<number, string>();
  const reserved = Object.values(BOARD_ART_BUTTONS[board] ?? {});
  for (let pin = 0; pin < 64; pin++) {
    const label = pinLabel(board, pin);
    if (label && pinEnabled(input, pin) && !reserved.includes(pin)) options.set(pin, label);
  }
  for (const channel of channels) {
    const pin = adcChannelGpio(board, channel);
    if (pin !== undefined && !options.has(pin)) options.set(pin, adcChannelLabel(board, channel));
  }
  return options;
}

export function PinPanel({ board, input, selection, close, specs, devices, gpio }: {
  board: Board; input: BoardInputProps; selection: Selection; close: () => void;
  specs: string[]; devices: BusDeviceInfo[]; gpio?: GpioSnapshot;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const [pin, select] = useState(selection.pin);
  const [manual, setManual] = useState(false);
  const channels = input.caps ? adcChannels(input.caps) : [];
  const options = pinOptions(board, input, channels);
  options.set(selection.pin, selection.label);
  const anchor = pin === selection.pin ? selection.anchor :
    selection.anchor.closest(".workbench-sidebar")?.querySelector<SVGGElement>(`[data-gpio="${pin}"]`);
  const label = anchor?.dataset.pinNameFull ?? options.get(pin) ?? selection.label;
  const connector = anchor?.closest("[data-connector]")?.getAttribute("data-connector");
  const number = anchor?.dataset.physical;
  const state = readPinState(gpio, pin);
  const level = input.driven.get(pin);
  const locked = !input.enabled || input.pending?.has(pin);
  const voltage = input.analogByPin?.get(pin);
  const output = state.oe ? (state.out ? "High" : "Low") : "";
  const wired = specs.flatMap((spec, index) => {
    const mark = headerSignal(devicePins([spec], devices[index] ? [devices[index]] : [], board), label, pin);
    return mark ? [`${spec.split(/[@,]/)[0].toUpperCase()} ${mark.signal}`] : [];
  });

  useLayoutEffect(() => {
    const el = panel.current!;
    const target = anchor ?? selection.anchor;
    function position() {
      const box = (target.querySelector("rect") ?? target).getBoundingClientRect();
      const left = box.right + 10 + el.offsetWidth <= innerWidth ? box.right + 10 : box.left - el.offsetWidth - 10;
      el.style.setProperty("--pin-x", Math.max(8, Math.min(left, innerWidth - el.offsetWidth - 8)) + "px");
      el.style.setProperty("--pin-y", Math.max(8, Math.min(box.top, innerHeight - el.offsetHeight - 8)) + "px");
    }
    let frame = 0;
    function follow() {
      if (!frame) frame = requestAnimationFrame(() => {
        frame = 0;
        position();
      });
    }
    function dismiss() {
      close();
      target.focus({ preventScroll: true });
    }
    function outside(event: MouseEvent) {
      const node = event.target as Element;
      if (!el.contains(node) && !node.closest?.("[data-gpio], .board-zoom")) dismiss();
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") dismiss();
    }
    position();
    el.focus({ preventScroll: true });
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(position);
    observer?.observe(el);
    document.addEventListener("boardmove", follow);
    window.addEventListener("resize", position);
    window.addEventListener("scroll", position, true);
    document.addEventListener("click", outside);
    document.addEventListener("keydown", escape);
    return () => {
      if (frame) cancelAnimationFrame(frame);
      observer?.disconnect();
      document.removeEventListener("boardmove", follow);
      window.removeEventListener("resize", position);
      window.removeEventListener("scroll", position, true);
      document.removeEventListener("click", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [anchor, selection, close]);

  return createPortal(<div className="pin-panel" role="dialog" aria-label={label} tabIndex={-1} ref={panel}>
    <header>
      <select aria-label="Pin" value={pin} onChange={event => { select(Number(event.target.value)); setManual(false); }}>
        {[...options].map(([id, text]) => <option key={id} value={id}>{id === pin ? label : text}</option>)}
      </select>
      {number && <small>{connector && connector + " "}pin {number}</small>}
      <strong>{voltage !== undefined ? `${voltage / 1000} V` : output}</strong>
      <button aria-label="Close pin" onClick={() => { close(); (anchor ?? selection.anchor).focus({ preventScroll: true }); }}>×</button>
    </header>
    {!!wired.length && <div className="pin-wiring">
      <span>Wired to {wired.join(", ")}</span>
      <button aria-expanded={manual} onClick={() => setManual(!manual)}>Drive by hand</button>
    </div>}
    {(!wired.length || manual) && <section aria-label="Input">
      {pinEnabled(input, pin) && pinLabel(board, pin) && <div className="pin-levels">
        <button className="pin-switch" role="switch" aria-label="Drive high" data-level={level}
          aria-description={level === "low" ? "Driven low" : level ? undefined : "Not driven"}
          aria-checked={level === "high"} disabled={locked}
          onClick={() => input.onDrive(pin, level === "high" ? "low" : "high")}>
          <i aria-hidden="true" />{level === "high" ? "High" : level === "low" ? "Low" : "Not driven"}
        </button>
        {level && <button disabled={locked} onClick={() => input.onDrive(pin, "release")}>Release</button>}
      </div>}
      {channels.filter(channel => adcChannelGpio(board, channel) === pin).map(channel =>
        <AnalogRow key={channel} board={board} input={input} channel={channel} />)}
    </section>}
  </div>, document.body);
}
