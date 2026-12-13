import { useEffect, useRef, useState } from "react";
import type { Board } from "../../wasm";
import type { BoardInputProps } from "./pinInput";
import { CollapsibleInputList } from "./CollapsibleInputList";
import { adcChannels, adcChannelLabel, adcFullScaleMillivolts, clampMillivolts, formatMillivolts, nextAnalogCommit } from "./adcInput";
import { nucleo64Profile } from "./nucleo64";

function AnalogRow({ board, channel, input, disabledReasonId }: { board: Board; channel: number; input: BoardInputProps; disabledReasonId?: string }) {
  const applied = input.analog?.get(channel);
  const pending = input.pendingAnalog?.get(channel);
  const fullScale = adcFullScaleMillivolts(board);
  const label = adcChannelLabel(board, channel);
  const [draft, setDraft] = useState<string | null>(null);
  const draftRef = useRef<string | null>(null);
  const sliderRef = useRef<HTMLInputElement>(null);
  const value = draft ?? (pending === undefined ? (applied === undefined ? "" : String(applied)) : String(pending));
  const updateDraft = (next: string) => { draftRef.current = next; setDraft(next); };
  const commit = () => {
    const current = draftRef.current;
    if (current === null) return;
    draftRef.current = null;
    setDraft(null);
    if (!input.enabled || pending !== undefined) return;
    const next = nextAnalogCommit(current, applied, fullScale);
    // One input per gesture keeps recorded replays deterministic and small.
    if (next !== undefined) input.onAnalog?.(channel, next);
  };
  const commitRef = useRef(commit);
  useEffect(() => { commitRef.current = commit; });
  useEffect(() => {
    const slider = sliderRef.current;
    if (!slider) return;
    const onChange = () => commitRef.current();
    slider.addEventListener("change", onChange);
    return () => slider.removeEventListener("change", onChange);
  }, []);
  const sliderValue = Number.isFinite(Number(value)) ? clampMillivolts(Number(value), fullScale) : 0;
  return <div className="analog-input-row" aria-busy={pending !== undefined || undefined}>
    <span>{label}</span>
    <input ref={sliderRef} type="range" min={0} max={fullScale} step={1} value={sliderValue}
      aria-label={`${label} voltage`} aria-valuetext={formatMillivolts(sliderValue)} aria-describedby={disabledReasonId}
      disabled={!input.enabled} onChange={(event) => updateDraft(event.currentTarget.value)}
      onPointerCancel={commit} onBlur={commit} />
    <label><input type="number" min={0} max={fullScale} step={1} value={value}
      aria-label={`${label} mV`} aria-describedby={disabledReasonId} disabled={!input.enabled}
      onChange={(event) => updateDraft(event.currentTarget.value)}
      onBlur={commit} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); commit(); } }} /> mV</label>
    <span className="analog-applied">{applied === undefined ? "not set" : formatMillivolts(applied)}</span>
  </div>;
}

export function AnalogInputPanel({ board, input }: { board: Board; input?: BoardInputProps }) {
  if (!input?.caps) return null;
  const channels = adcChannels(input.caps);
  if (channels.length === 0) return null;
  const count = channels.filter((channel) => input.analog?.has(channel)).length;
  // Blue Pill exposes every external ADC channel on the header, in one contiguous bank.
  const arduino = nucleo64Profile(board)?.arduinoAdcChannels;
  const headerChannels = arduino ? arduino.filter((channel) => channels.includes(channel)) : channels;
  const moreChannels = arduino ? channels.filter((channel) => !arduino.includes(channel)) : [];
  return <CollapsibleInputList className="analog-input-list" summary={`Analog inputs${count ? ` (${count} set)` : ""}`} enabled={input.enabled} disabledReason={input.disabledReason}>
    {(disabledReasonId) => <>
      {headerChannels.map((channel) => <AnalogRow key={`${board}-${channel}`} board={board} channel={channel} input={input} disabledReasonId={disabledReasonId} />)}
      {moreChannels.length > 0 && <MoreAnalogChannels board={board} channels={moreChannels} input={input} disabledReasonId={disabledReasonId} />}
    </>}
  </CollapsibleInputList>;
}

function MoreAnalogChannels({ board, channels, input, disabledReasonId }: { board: Board; channels: number[]; input: BoardInputProps; disabledReasonId?: string }) {
  const [open, setOpen] = useState(false);
  return <details className="analog-more-channels" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary>More channels ({channels.length})</summary>
    {open && channels.map((channel) => <AnalogRow key={`${board}-${channel}`} board={board} channel={channel} input={input} disabledReasonId={disabledReasonId} />)}
  </details>;
}
