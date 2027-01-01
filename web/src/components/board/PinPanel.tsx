import { pinLabel } from "../../nativeBoard";
import { useState } from "react";
import { BoardPanel } from "./BoardPanel";
import { BOARD_ART_BUTTONS } from "../../boards";
import { componentPins, headerSignal, type BusComponentInfo } from "../../connected/busComponents";
import { componentTitle } from "../../connected/components";
import type { Board } from "../../wasm";
import type { GpioSnapshot } from "../../session/protocol";
import { adcChannelGpio, adcChannelLabel, adcChannels } from "./adcInput";
import { AnalogRow } from "./AnalogRow";
import { readPinState } from "@sksat/mimop-component-view";
import { pinEnabled, type BoardInputProps } from "./adapter";

export interface Selection { pin: number; label: string; anchor: SVGGElement }

function pinOptions(board: Board, input: BoardInputProps, channels: number[]) {
  const options = new Map<number, string>();
  const reserved = Object.values(BOARD_ART_BUTTONS[board] ?? {});
  for (let pin = 0; pin < 128; pin++) {
    const label = pinLabel(board, pin);
    if (label && pinEnabled(input, pin) && !reserved.includes(pin)) options.set(pin, label);
  }
  for (const channel of channels) {
    const pin = adcChannelGpio(board, channel);
    if (pin !== undefined && !options.has(pin)) options.set(pin, adcChannelLabel(board, channel));
  }
  return options;
}

export function PinPanel({ board, input, selection, close, specs, componentStatus, gpio }: {
  board: Board; input: BoardInputProps; selection: Selection; close: () => void;
  specs: string[]; componentStatus: BusComponentInfo[]; gpio?: GpioSnapshot;
}) {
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
  const functions = input.caps?.pinFunctions?.[pin] ?? [];
  const selected = gpio?.functions?.[pin] ?? 0;
  const wired = specs.flatMap((spec, index) => {
    const mark = headerSignal(componentPins([spec], componentStatus[index] ? [componentStatus[index]] : [], board), label, pin);
    return mark ? [`${mark.signal} of ${componentTitle(spec)}`] : [];
  });

  return <BoardPanel target={anchor ?? selection.anchor} label={label} close={close}>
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
          aria-description={input.disabledReason ?? (level === "low" ? "Driven low" : level ? undefined : "Not driven")}
          aria-checked={level === "high"} disabled={locked}
          onClick={() => input.onDrive(pin, level === "high" ? "low" : "high")}>
          <i aria-hidden="true" />{level === "high" ? "High" : level === "low" ? "Low" : "Not driven"}
        </button>
        {level && <button disabled={locked} aria-description={input.disabledReason} onClick={() => input.onDrive(pin, "release")}>Release</button>}
      </div>}
      {channels.filter(channel => adcChannelGpio(board, channel) === pin).map(channel =>
        <AnalogRow key={channel} board={board} input={input} channel={channel} />)}
    </section>}
    {!!functions.length && <ul className="pin-functions" aria-label="Pin functions">
      {functions.map((name, index) => {
        const current = (selected >>> index & 1) !== 0;
        return <li key={name} aria-current={current || undefined} title={current ? "Selected by firmware" : undefined}>{name}</li>;
      })}
    </ul>}
  </BoardPanel>;
}
