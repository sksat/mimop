import { useState } from "react";
import { BoardPanel } from "../components/board/BoardPanel";
import { ComponentFields } from "../components/ComponentFields";
import { ComponentIcon } from "../components/ComponentIcon";
import { canDriveGpio, type InputCapabilities } from "../recording/types";
import type { Board } from "../wasm";
import { modulePins, type BusComponentInfo } from "./busComponents";
import { componentTitle, draftError, editComponent, editedSpec, kindOf } from "./components";
import { componentFlags, componentLimitError, isControl, removeComponent, replaceComponent } from "./specs";

export interface ComponentEditing {
  /** A panel closes when this changes. */
  project: object;
  caps?: InputCapabilities;
  disabledReason?: string;
  error?: string | null;
  onChange: (specs: string[], replaced?: { from: string; to: string }) => void;
}
interface Props extends ComponentEditing {
  board: Board;
  specs: string[];
  index: number;
  live?: BusComponentInfo;
  /** What the component does now, if the drawing knows it. */
  state?: string;
  target: HTMLElement;
  /** Where the focus returns. Null leaves it where it is. */
  opener: HTMLElement | null;
  close: () => void;
  onApply: (spec: string) => void;
}

function Settings({ board, specs, index, caps, disabledReason, error, onChange, onApply, cancel }: Omit<Props, "target" | "opener" | "close"> & { cancel: () => void }) {
  const spec = specs[index];
  const others = removeComponent(specs, index);
  const draft = editComponent(spec, board, others, gpio => !caps || canDriveGpio(caps, gpio))!;
  const [edits, setEdits] = useState<Record<string, string>>({});
  const values = { ...draft.values, ...edits };
  const next = editedSpec(spec, draft, values);
  const changed = next !== spec;
  const problem = changed ? draftError(draft, values, board) ?? componentLimitError(others, next) ??
    (replaceComponent(specs, index, next) === specs ? "This component is already connected." : undefined) : undefined;
  return <form className="component-form" aria-label="Settings" onSubmit={event => {
    event.preventDefault();
    if (disabledReason || problem || !changed) return;
    onApply(next);
    onChange(replaceComponent(specs, index, next), { from: spec, to: next });
  }}>
    <ComponentFields draft={draft} values={values} disabled={!!disabledReason} set={(id, value) => setEdits({ ...edits, [id]: value })} />
    {(problem ?? error) && <p role="alert">{problem ?? error}</p>}
    <p className="boot-hint">{disabledReason ?? "A change restarts the firmware."}</p>
    <div className="component-actions">
      <button className="btn" type="button" onClick={cancel}>Cancel</button>
      <button className="btn" disabled={!!disabledReason || !changed || !!problem}>Apply</button>
    </div>
  </form>;
}

function Properties({ board, specs, index, live, state }: Pick<Props, "board" | "specs" | "index" | "live" | "state">) {
  const spec = specs[index];
  const settings = editComponent(spec, board, [], () => true);
  return <dl className="component-properties">
    {state !== undefined && <><dt>State</dt><dd>{state}</dd></>}
    {!isControl(spec) && <><dt>{live ? "Controller" : "State"}</dt>
      <dd>{live ? live.routed ? live.instance : `${live.instance}, pins not set up by the firmware` : "Starts with the next firmware"}</dd></>}
    {live && live.selected !== null && <><dt>Chip select</dt><dd>{live.selected ? "Active" : "Inactive"}</dd></>}
    {settings?.kind.options.map(({ id, label, choices, fallback }) => id !== "name" && <div key={id}>
      <dt>{label}</dt>
      <dd>{choices?.find(({ value }) => value === settings.values[id])?.label ?? (settings.values[id] || fallback)}</dd>
    </div>)}
    {modulePins(spec, live, board).map(({ signal, pin, linked, reason }) => <div key={signal}>
      <dt>{signal === "PIN" ? "Pin" : signal.toUpperCase()}</dt>
      <dd>{pin}{!linked && reason && <small>{reason}</small>}</dd>
    </div>)}
  </dl>;
}

export function ComponentPanel({ target, opener, ...props }: Props) {
  const { specs, index, close, disabledReason, onChange } = props;
  const [editing, setEditing] = useState(false);
  const spec = specs[index];
  const title = componentTitle(spec);
  const kind = kindOf(spec);
  return <BoardPanel target={target} opener={opener} label={`${title} properties`} close={close}>
    <header className="component-heading">
      <ComponentIcon id={kind?.id} />
      <div>
        <strong>{title}</strong>
        {kind && <small>{kind.detail}</small>}
      </div>
      <button aria-label="Close properties" onClick={() => { close(); opener?.focus({ preventScroll: true }); }}>×</button>
    </header>
    {editing && kind ? <Settings key={spec} {...props} cancel={() => setEditing(false)} /> : <>
      <Properties {...props} />
      <div className="component-actions">
        {kind && <button className="btn" onClick={() => setEditing(true)}>Edit</button>}
        <button className="btn" disabled={!!disabledReason} title={disabledReason} onClick={() => {
          close();
          onChange(removeComponent(specs, index));
        }}>Remove</button>
      </div>
      <code className="component-flag">{componentFlags([spec]).trim()}</code>
    </>}
  </BoardPanel>;
}
