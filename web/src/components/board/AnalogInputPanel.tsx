import { useState } from "react";
import type { Board } from "../../wasm";
import type { BoardInputProps } from "./pinInput";
import { adcChannels, adcChannelLabel, adcFullScaleMillivolts, clampMillivolts, formatMillivolts, nextAnalogCommit } from "./adcInput";

function AnalogRow({ board, channel, input }: { board: Board; channel: number; input: BoardInputProps }) {
  const applied = input.analog?.get(channel);
  const fullScale = adcFullScaleMillivolts(board);
  const label = adcChannelLabel(board, channel);
  const [draft, setDraft] = useState<string | null>(null);
  const value = draft ?? (applied === undefined ? "" : String(applied));
  const commit = () => {
    if (draft === null) return;
    const next = nextAnalogCommit(draft, applied, fullScale);
    setDraft(null);
    if (input.enabled && next !== undefined) input.onAnalog?.(channel, next);
  };
  return <div className="analog-input-row">
    <span>{label}</span>
    <input type="range" min={0} max={fullScale} step={1} value={Number.isFinite(Number(value)) ? clampMillivolts(Number(value), fullScale) : 0}
      aria-label={`${label} voltage`} disabled={!input.enabled} onChange={(event) => setDraft(event.currentTarget.value)}
      onPointerUp={commit} onKeyUp={(event) => { if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(event.key)) commit(); }} />
    <label><input type="number" min={0} max={fullScale} step={1} value={value}
      aria-label={`${label} mV`} disabled={!input.enabled} onChange={(event) => setDraft(event.currentTarget.value)}
      onBlur={commit} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); commit(); } }} /> mV</label>
    <span className="analog-applied">{applied === undefined ? "not set" : formatMillivolts(applied)}</span>
  </div>;
}

export function AnalogInputPanel({ board, input }: { board: Board; input?: BoardInputProps }) {
  const [open, setOpen] = useState(false);
  if (!input?.caps) return null;
  const channels = adcChannels(input.caps);
  if (channels.length === 0) return null;
  const count = channels.filter((channel) => input.analog?.has(channel)).length;
  return <details className="pin-input-list analog-input-list" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary>Analog inputs{count ? ` (${count} set)` : ""}</summary>
    {open && <div className="pin-input-list-body">
      {!input.enabled && <p>{input.disabledReason ?? "Pins are unavailable"}</p>}
      {channels.map((channel) => <AnalogRow key={channel} board={board} channel={channel} input={input} />)}
    </div>}
  </details>;
}
