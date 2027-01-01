import { useId, useState } from "react";
import { componentPins, type BusComponentInfo } from "../connected/busComponents";
import { addComponent, componentLimitError, isControl, MAX_CONTROLS, MAX_BUS_COMPONENTS, removeComponent } from "../connected/specs";
import { componentKinds, componentTitle, draftComponent, draftError, draftSpec, kindOf, type Draft } from "../connected/components";
import { canDriveGpio, type InputCapabilities } from "../recording/types";
import type { Board } from "../wasm";
import { ComponentIcon } from "./ComponentIcon";

interface Props {
  board: Board;
  caps?: InputCapabilities;
  supported: boolean;
  specs: string[];
  componentStatus: BusComponentInfo[];
  running: boolean;
  busy: boolean;
  disabledReason?: string;
  error?: string | null;
  onChange: (specs: string[], image?: Uint8Array) => void;
}
type AddProps = Pick<Props, "board" | "specs" | "onChange"> & { disabled: boolean };

function DraftForm({ draft, board, specs, disabled, onChange }: AddProps & { draft: Draft }) {
  const [values, setValues] = useState(draft.values);
  const set = (id: string, value: string) => setValues({ ...values, [id]: value });
  const [image, setImage] = useState<Uint8Array>();
  const [fileError, setFileError] = useState<string>();
  const [reading, setReading] = useState(false);
  const spec = image ? draft.kind.id + ",bank=" + values.bank + ",image=upload-" + draft.kind.id + "-" + values.bank
    : draftSpec(draft, values, board);
  const problem = fileError ?? draftError(draft, values, board) ?? componentLimitError(specs, spec) ??
    (addComponent(specs, spec) === specs ? "This component is already connected." : undefined);
  return <form className="component-form" onSubmit={event => {
    event.preventDefault();
    if (disabled || problem || reading) return;
    const next = addComponent(specs, spec);
    if (image) onChange(next, image);
    else onChange(next);
  }}>
    {draft.kind.options.map(({ id, label, choices }) => <label key={id}>{label}
      {choices ? <select value={values[id]} disabled={disabled || (id === "size" && !!image)} onChange={event => set(id, event.target.value)}>
        {choices.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
      </select> : <input value={values[id]} maxLength={16} disabled={disabled} onChange={event => set(id, event.target.value)} />}
    </label>)}
    {draft.kind.signals.map(signal => <label key={signal}>{signal === "pin" ? "Pin" : signal.toUpperCase()}
      <select value={values[signal]} disabled={disabled} onChange={event => set(signal, event.target.value)}>
        <option value="" disabled>Choose a pin</option>
        {draft.pins[signal].map(({ name, label, usedBy }) =>
          <option key={name} value={name} disabled={!!usedBy}>{usedBy ? `${label}: ${usedBy}` : label}</option>)}
      </select>
    </label>)}
    {values.bank && <label>Initial image
      <input type="file" disabled={disabled || reading} onChange={async event => {
        const file = event.target.files?.[0];
        setImage(undefined);
        setFileError(undefined);
        if (!file) return;
        if (file.size > 268435456 || !file.size) {
          setFileError("Choose a nonempty image up to 256 MiB.");
          return;
        }
        setReading(true);
        try { setImage(new Uint8Array(await file.arrayBuffer())); }
        catch { setFileError("Could not read this image."); }
        finally { setReading(false); }
      }} />
    </label>}
    {image && <small>{image.length} bytes</small>}
    <button className="btn" disabled={disabled || reading || !!problem}>Add</button>
    {problem && <p role="alert">{problem}</p>}
  </form>;
}

function SpecForm({ specs, disabled, onChange }: AddProps) {
  const [input, setInput] = useState("");
  const next = addComponent(specs, input);
  const limitError = input.trim() && componentLimitError(specs, input.trim());
  return <details className="component-spec">
    <summary>Add with a CLI spec</summary>
    <p className="boot-hint">The value of the <code>--component</code> option of <code>mimop run</code>.</p>
    <form className="component-entry-row" onSubmit={event => {
      event.preventDefault();
      if (!disabled && next !== specs) onChange(next);
    }}>
      <input className="speed-select" aria-label="Component spec" placeholder="button,pin=GP7,name=A" disabled={disabled}
        value={input} onChange={event => setInput(event.target.value)} />
      <button className="btn" disabled={disabled || next === specs}>Add spec</button>
      {limitError && <span role="alert">{limitError}</span>}
    </form>
  </details>;
}

function AddComponent({ caps, ...props }: AddProps & Pick<Props, "caps">) {
  const { board, specs, disabled } = props;
  const [selected, select] = useState<string>();
  const id = useId();
  const controls = specs.filter(isControl).length;
  return <section aria-labelledby={id}>
    <h2 id={id}>Add a component</h2>
    {componentKinds(board).map(kind => {
      const control = kind.id === "led" || kind.id === "button" || kind.id === "joystick";
      const full = control ? controls >= MAX_CONTROLS : specs.length - controls >= MAX_BUS_COMPONENTS;
      const open = selected === kind.id && !full;
      return <div className="component-kind" key={kind.id}>
        <button className="component-option" type="button" disabled={disabled || full} aria-expanded={open}
          onClick={() => select(open ? undefined : kind.id)}>
          <ComponentIcon id={kind.id} />
          <span><strong>{kind.title}</strong><small>{full ? `At most ${control ? MAX_CONTROLS : MAX_BUS_COMPONENTS} fit on a board` : kind.detail}</small></span>
        </button>
        {open && <DraftForm {...props} draft={draftComponent(kind, board, specs, gpio => !caps || canDriveGpio(caps, gpio))} />}
      </div>;
    })}
    <SpecForm {...props} />
  </section>;
}

export function Components({ board, caps, supported, specs, componentStatus, running, busy, disabledReason, error, onChange }: Props) {
  if (!supported) return null;
  const reason = disabledReason ?? (running ? "Pause before changing components" : busy ? "Wait for loading to finish" : undefined);
  return <div role="group" aria-label="Components" className="components">
    {specs.length > 0 && <h2>Connected</h2>}
    {specs.map((spec, index) => {
      const bus = (s: string) => !isControl(s) && !/^(sram|nor|nand|sdram),/.test(s);
      const live = bus(spec) ? componentStatus[specs.slice(0, index).filter(bus).length] : undefined;
      const status = live && [live.instance, live.routed ? "connected" : "pins not set up by the firmware",
        ...live.selected === null ? [] : [live.selected ? "CS active" : "CS inactive"]].join(", ");
      return <div key={spec} className="component-entry" data-spec={spec}>
        <ComponentIcon id={kindOf(spec)?.id} />
        <div>
          <strong>{componentTitle(spec)}</strong>
          <small>{[...componentPins([spec], live ? [live] : [], board).values()].map(({ signal, pin }) => signal === "PIN" ? pin : `${signal.toUpperCase()} ${pin}`).join(", ")}</small>
          {(status || !isControl(spec)) && <small>{status || "Starts with the next firmware"}</small>}
          {live && !live.routed && live.signals?.filter(s => !s.linked).map(s =>
            <small key={s.signal}>{s.reason ?? `${s.signal} ${s.pin} disconnected`}</small>)}
        </div>
        <button className="btn" type="button" disabled={!!reason} aria-label={`Remove ${componentTitle(spec)}`} onClick={() => onChange(removeComponent(specs, index))}>Remove</button>
      </div>;
    })}
    {reason && <p className="boot-hint">{reason}</p>}
    {error && <p role="alert" className="boot-hint">{error}</p>}
    <AddComponent key={board + JSON.stringify(specs)} board={board} caps={caps} specs={specs} disabled={!!reason} onChange={onChange} />
    <p className="boot-hint">A change restarts the firmware.</p>
  </div>;
}
