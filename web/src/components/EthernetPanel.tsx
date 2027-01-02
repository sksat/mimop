import { memo, useState } from "react";
import type { FrameLog } from "../ethernet/frames";
import { pcap } from "../ethernet/pcap";
import { saveFile } from "../saveFile";
import { mac, summary } from "../ethernet/summary";

export interface EthernetProps {
  board: string;
  plugged: boolean;
  pending: boolean;
  disabledReason?: string;
  capture: ReturnType<FrameLog["snapshot"]>;
  onCable: (plugged: boolean) => void;
  onClear: () => void;
}

const FrameTable = memo(function FrameTable({ capture }: Pick<EthernetProps, "capture">) {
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

export function EthernetPanel({ board, plugged, pending, disabledReason, capture, onCable, onClear }: EthernetProps) {
  const [error, setError] = useState("");
  const save = () => {
    setError("");
    void saveFile(`${board}.pcap`, "Packet capture",
      new Blob([pcap(capture.frames())], { type: "application/vnd.tcpdump.pcap" }))
      .catch(error => setError(`Could not save the file: ${error}`));
  };
  return <>
    <header>Ethernet</header>
    <div className="boot-mmio-body">
      <div className="component-entry-row">
        <span role="status">Cable {plugged ? "plugged in" : "unplugged"}</span>
        <button className="btn" type="button" disabled={!!disabledReason} aria-description={disabledReason} aria-busy={pending || undefined} onClick={() => onCable(!plugged)}>
          {plugged ? "Unplug cable" : "Plug in cable"}
        </button>
      </div>
      {disabledReason && <p className="boot-hint">{disabledReason}</p>}
      <p className="boot-hint">The PHY needs 100 ms of virtual time to bring up the link.</p>
      <p>{capture.count} frames · {capture.dropped} dropped{capture.count > 200 && " · showing last 200"}</p>
      <FrameTable capture={capture} />
      <div className="ethernet-actions">
        <button className="btn" type="button" disabled={!capture.count} onClick={save}>Save .pcap…</button>
        <button className="btn" type="button" onClick={onClear}>Clear</button>
      </div>
      {error && <p role="alert">{error}</p>}
    </div>
  </>;
}
