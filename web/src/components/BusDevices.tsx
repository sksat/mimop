import { useId, useState } from "react";
import { addDevice, deviceLimitError, deviceExamples, MAX_DEVICES, removeDevice, type BusDeviceInfo } from "../devices/busDevices";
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
  const list = useId();
  const next = addDevice(specs, input);
  const full = specs.length >= MAX_DEVICES;
  const limitError = (full || input.trim()) && deviceLimitError(specs, input.trim());
  return <form className="bus-device-row" onSubmit={event => {
    event.preventDefault();
    if (!disabled && !full && next !== specs) onChange(next);
  }}>
    <input className="speed-select" list={list} aria-label="Device spec" placeholder={full ? `${MAX_DEVICES} devices maximum` : "Model and pins"} disabled={disabled || full}
      value={input} onChange={event => setInput(event.target.value)} />
    <datalist id={list}>{deviceExamples(board).map(spec => <option key={spec} value={spec} />)}</datalist>
    <button className="btn" disabled={disabled || full || next === specs}>Add</button>
    {limitError && <span role="alert">{limitError}</span>}
  </form>;
}

export function BusDevices({ board, supported, specs, devices, running, busy, disabledReason, error, onChange }: Props) {
  if (!supported) return null;
  const reason = disabledReason ?? (running ? "Pause before changing SPI / I2C devices" : busy ? "Wait for loading to finish" : undefined);
  return <details className="boot-mmio-settings" aria-label="SPI / I2C devices">
    <summary>SPI / I2C devices</summary>
    <div className="boot-mmio-body">
      {specs.map((spec, index) => {
        const live = devices[index];
        return <div key={spec} className="bus-device">
          <code>{spec}</code>
          {live && !live.routed && live.signals?.filter(s => !s.linked).map(s =>
            <div key={s.signal}>{s.reason ?? `${s.signal} ${s.pin} disconnected`}</div>)}
          <div className="bus-device-row">
            {live ? <>
              <span>{live.instance}</span>
              <span className="boot-badge">{live.routed ? "routed" : "pins not muxed"}</span>
              {live.selected !== null && <span>{live.selected ? "CS active" : "CS inactive"}</span>}
            </> : <span>Pending firmware load</span>}
            <button className="btn" type="button" disabled={!!reason} aria-label={`Remove ${spec}`} onClick={() => onChange(removeDevice(specs, index))}>Remove</button>
          </div>
        </div>;
      })}
      <AddDevice key={JSON.stringify(specs)} board={board} specs={specs} disabled={!!reason} onChange={onChange} />
      <p className="boot-hint">Changing devices reloads the current firmware.</p>
      {reason && <p className="boot-hint">{reason}</p>}
      {error && <p role="alert" className="boot-hint">{error}</p>}
    </div>
  </details>;
}
