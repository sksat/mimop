import type { Frame } from "./frames.ts";

// record/src/pcap.rs Writer: nanosecond timestamps, Ethernet without FCS.
export function pcap(frames: Frame[]) {
  const bytes = new Uint8Array(frames.reduce((n, frame) => n + 16 + frame.data.length, 24));
  const view = new DataView(bytes.buffer);
  let offset = 0;
  const word = (value: number) => {
    view.setUint32(offset, value, true);
    offset += 4;
  };
  [0xa1b23c4d, 0x00040002, 0, 0, 262144, 1].forEach(word);
  for (const { ns, data } of frames) {
    const seconds = ns / 1000000000n;
    if (ns < 0n || seconds > 0xffffffffn) throw RangeError("pcap seconds overflow");
    word(Number(seconds));
    word(Number(ns % 1000000000n));
    word(data.length);
    word(data.length);
    bytes.set(data, offset);
    offset += data.length;
  }
  return bytes;
}
