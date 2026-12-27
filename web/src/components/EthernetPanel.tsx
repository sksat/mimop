import { memo, useState } from "react";
import type { FrameLog } from "../ethernet/frames";
import { pcap } from "../ethernet/pcap";
import { mac, summary } from "../ethernet/summary";

interface Props {
  board: string;
  plugged: boolean;
  pending: boolean;
  disabledReason?: string;
  capture: ReturnType<FrameLog["snapshot"]>;
  onCable: (plugged: boolean) => void;
  onClear: () => void;
}

const FrameTable = memo(function FrameTable({ capture }: Pick<Props, "capture">) {
  const { recent, count, dropped } = capture;
  return <div className="ethernet-scroll" tabIndex={0} role="region" aria-label="Recent Ethernet frames">
    <table>
      <thead><tr><th>Time (s)</th><th>Direction</th><th>Source</th><th>Destination</th><th>Bytes</th><th>Summary</th></tr></thead>
      <tbody>{recent.toReversed().map(({ ns, source, data }, i) =>
        <tr key={count + dropped - 1 - i}>
          <td>{String(ns / 1000000000n)}.{String(ns / 1000n % 1000000n).padStart(6, "0")}</td>
          <td>{source === 0 ? "from board" : "to board"}</td>
          <td>{mac(data, 6)}</td><td>{mac(data, 0)}</td>
          <td>{data.length}</td><td>{summary(data)}</td>
        </tr>)}</tbody>
    </table>
  </div>;
});

export function EthernetPanel({ board, plugged, pending, disabledReason, capture, onCable, onClear }: Props) {
  const [open, setOpen] = useState(false);
  const download = () => {
    const url = URL.createObjectURL(new Blob([pcap(capture.frames())], { type: "application/vnd.tcpdump.pcap" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${board}.pcap`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 0);
  };
  return <details className="boot-mmio-settings" aria-label="Ethernet" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>Ethernet</summary>
    <div className="boot-mmio-body">
      <div className="bus-device-row">
        <span role="status">Cable {plugged ? "plugged in" : "unplugged"}</span>
        <button className="btn" type="button" disabled={!!disabledReason} aria-busy={pending || undefined} onClick={() => onCable(!plugged)}>
          {plugged ? "Unplug cable" : "Plug in cable"}
        </button>
      </div>
      {disabledReason && <p className="boot-hint">{disabledReason}</p>}
      <p className="boot-hint">The PHY needs 100 ms of virtual time to bring up the link.</p>
      <p>{capture.count} frames · {capture.dropped} dropped{capture.count > 200 && " · showing last 200"}</p>
      {open && <FrameTable capture={capture} />}
      <div className="ethernet-actions">
        <button className="btn" type="button" disabled={!capture.count} onClick={download}>Download .pcap</button>
        <button className="btn" type="button" onClick={onClear}>Clear</button>
      </div>
    </div>
  </details>;
}
