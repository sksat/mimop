import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { TerminalSession } from "../terminal/session";
import type { RecordedInput } from "../recording/types";
import { formatTime } from "../components/time";

interface Props {
  tick: number;
  sysClkHz: number;
  terminals: TerminalSession;
  entries: RecordedInput[];
}

// UART chunks have no timestamp. Use the latest virtual clock sample and
// double the interval as the run grows to bound both storage and rendering.
export function Timeline({ tick, sysClkHz, terminals, entries }: Props) {
  const [bursts, setBursts] = useState<number[]>([]);
  const interval = Math.max(1, sysClkHz / 100) *
    2 ** Math.max(0, Math.ceil(Math.log2(tick / Math.max(1, sysClkHz * 2))));
  const clock = useRef({ tick, interval });
  useLayoutEffect(() => { clock.current = { tick, interval }; }, [tick, interval]);
  useLayoutEffect(() => {
    let frame: number | undefined;
    let last = -1;
    let marks = new Set<number>();
    const off = terminals.uart.map(port => port.subscribe(chunk => {
      if (chunk === null) {
        last = -1;
        marks.clear();
      } else {
        const { tick, interval } = clock.current;
        const start = Math.floor(tick / interval) * interval;
        if (last === start) return;
        last = start;
        marks.add(start);
      }
      if (frame === undefined) frame = requestAnimationFrame(() => {
        frame = undefined;
        const { interval } = clock.current;
        marks = new Set([...marks].map(t => Math.floor(t / interval) * interval));
        setBursts([...marks]);
      });
    }));
    return () => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      off.forEach(remove => remove());
    };
  }, [terminals]);

  const inputs = useMemo(() => [...new Set(entries.map(entry =>
    Math.floor(entry.tick / interval) * interval))], [entries, interval]);
  const left = (time: number) => Math.min(100, 100 * time / Math.max(1, tick)) + "%";
  return <>
    <strong>Timeline</strong>
    <div className="track" aria-label="Activity" role="img">
      {bursts.map(time => <i key={time} className="uart-mark" style={{ left: left(time) }} />)}
      {inputs.map(time => <i key={time} className="input-mark" style={{ left: left(time) }} />)}
    </div>
    <span className="elapsed" title={tick.toLocaleString() + " ticks"}>
      {sysClkHz > 0 ? formatTime(tick, sysClkHz) : "—"}
    </span>
  </>;
}
