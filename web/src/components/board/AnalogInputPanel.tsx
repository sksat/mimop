import { useState } from "react";
import type { Board } from "../../wasm";
import type { BoardInputProps } from "./pinInput";
import { CollapsibleInputList } from "./CollapsibleInputList";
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
  if (!input?.caps) return null;
  const channels = adcChannels(input.caps);
  if (channels.length === 0) return null;
  const count = channels.filter((channel) => input.analog?.has(channel)).length;
  return <CollapsibleInputList className="analog-input-list" summary={`Analog inputs${count ? ` (${count} set)` : ""}`} enabled={input.enabled} disabledReason={input.disabledReason}>
    {channels.map((channel) => <AnalogRow key={channel} board={board} channel={channel} input={input} />)}
  </CollapsibleInputList>;
}
