import { useState } from "react";
import { addDevice, deviceLimitError, deviceExamples, MAX_DEVICES, MAX_CONTROLS, isControl, removeDevice, type BusDeviceInfo } from "../devices/busDevices";
import type { Board } from "../wasm";

interface Props {
  board: Board;
  supported: boolean;
  specs: string[];
  devices: BusDeviceInfo[];
  running: boolean;
  busy: boolean;
  disabledReason?: string;
  error?: string | null;
  onChange: (specs: string[]) => void;
}

function AddDevice({ board, specs, disabled, onChange }: Pick<Props, "board" | "specs" | "onChange"> & { disabled: boolean }) {
  const [input, setInput] = useState("");
  const [selected, select] = useState("");
  const next = addDevice(specs, input);
  const full = specs.length >= MAX_DEVICES + MAX_CONTROLS;
  const limitError = (full || input.trim()) && deviceLimitError(specs, input.trim());
  return <>
    {deviceExamples(board).reverse().map(spec => {
      const eeprom = spec.startsWith("24");
      const flash = spec.startsWith("w25");
      const rp = board.startsWith("pico") || board.includes("-rp");
      return <button className="part-option" type="button" key={spec} disabled={disabled || full}
        aria-pressed={selected === spec} onClick={() => { select(spec); setInput(spec); }}>
        <strong>{eeprom ? "24Cxx" : flash ? "W25Q" : spec.split(",")[0]}</strong>
        <span>{eeprom ? (rp ? "I²C EEPROM (unsupported on RP)" : "I²C EEPROM") : flash ? "SPI flash memory" : isControl(spec) ? "GPIO input" : "SPI display"}</span>
      </button>;
    })}
    {selected && <form className="bus-device-row" onSubmit={event => {
    event.preventDefault();
    if (!disabled && !full && next !== specs) onChange(next);
  }}>
    <input className="speed-select" aria-label="Device spec" placeholder={full ? `${MAX_DEVICES} devices maximum` : "Model and pins"} disabled={disabled || full}
      value={input} onChange={event => setInput(event.target.value)} />
    <button className="btn" disabled={disabled || full || next === specs}>Add</button>
    {limitError && <span role="alert">{limitError}</span>}
  </form>}
  </>;
}

export function BusDevices({ board, supported, specs, devices, running, busy, disabledReason, error, onChange }: Props) {
  if (!supported) return null;
  const reason = disabledReason ?? (running ? "Pause before changing SPI / I2C devices" : busy ? "Wait for loading to finish" : undefined);
  return <div role="group" aria-label="SPI / I2C devices">
    {specs.length > 0 && <strong>Connected</strong>}
    <div className="boot-mmio-body">
      {specs.map((spec, index) => {
        const live = isControl(spec) ? undefined : devices[specs.slice(0,index).filter(s=>!isControl(s)).length];
        return <div key={spec} className="bus-device">
          <code>{spec}</code>
          {live && !live.routed && live.signals?.filter(s => !s.linked).map(s =>
            <div key={s.signal}>{s.reason ?? `${s.signal} ${s.pin} disconnected`}</div>)}
          <div className="bus-device-row">
            {live ? <>
              <span>{live.instance}</span>
              <span className="boot-badge">{live.routed ? "routed" : "pins not muxed"}</span>
              {live.selected !== null && <span>{live.selected ? "CS active" : "CS inactive"}</span>}
            </> : <span>{isControl(spec)?"GPIO":"Pending firmware load"}</span>}
            <button className="btn" type="button" disabled={!!reason} aria-label={`Remove ${spec}`} onClick={() => onChange(removeDevice(specs, index))}>Remove</button>
          </div>
        </div>;
      })}
      <AddDevice key={board + JSON.stringify(specs)} board={board} specs={specs} disabled={!!reason} onChange={onChange} />
      <p className="boot-hint">Changing devices reloads the current firmware.</p>
      {reason && <p className="boot-hint">{reason}</p>}
      {error && <p role="alert" className="boot-hint">{error}</p>}
    </div>
  </div>;
}
