import { useEffect, useRef, useState } from "react";
import type { Board } from "../../wasm";
import type { BoardInputProps } from "./pinInput";
import { adcChannelLabel, adcFullScaleMillivolts, clampMillivolts, formatMillivolts, nextAnalogCommit } from "./adcInput";

export function AnalogRow({ board, channel, input }: { board: Board; channel: number; input: BoardInputProps }) {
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
      aria-label={`${label} voltage`} aria-valuetext={formatMillivolts(sliderValue)}
      disabled={!input.enabled} aria-description={input.disabledReason} onChange={(event) => updateDraft(event.currentTarget.value)}
      onPointerCancel={commit} onBlur={commit} />
    <label><input type="number" min={0} max={fullScale} step={1} value={value}
      aria-label={`${label} mV`} disabled={!input.enabled} aria-description={input.disabledReason}
      onChange={(event) => updateDraft(event.currentTarget.value)}
      onBlur={commit} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); commit(); } }} /> mV</label>
    <span className="analog-applied">{applied === undefined ? "not set" : formatMillivolts(applied)}</span>
  </div>;
}
