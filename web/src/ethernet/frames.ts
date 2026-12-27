export interface Frame {
  ns: bigint;
  source: 0 | 1;
  data: Uint8Array;
}

export function decodeFrames(bytes: Uint8Array): Frame[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const frames: Frame[] = [];
  for (let i = 0; i < bytes.length;) {
    if (i + 11 > bytes.length) throw Error("truncated Ethernet header");
    const ns = view.getBigUint64(i, true);
    const source = bytes[i + 8];
    if (source !== 0 && source !== 1) throw Error("invalid Ethernet source");
    const end = i + 11 + view.getUint16(i + 9, true);
    if (end > bytes.length) throw Error("truncated Ethernet data");
    // Eviction must free the payload independently of other frames in this batch.
    frames.push({ ns, source, data: bytes.slice(i + 11, end) });
    i = end;
  }
  return frames;
}

const capacity = 10000;
export class FrameLog {
  private ring: (Frame | undefined)[] = [];
  private bytes = 0;
  private total = 0;
  dropped = 0;

  clear() {
    this.ring = [];
    this.bytes = this.total = this.dropped = 0;
  }

  append(batch: Frame[]) {
    for (const frame of batch) {
      while (this.total - this.dropped >= capacity || this.bytes + frame.data.length > 8 * 1024 * 1024) {
        const index = this.dropped++ % capacity;
        this.bytes -= this.ring[index]!.data.length;
        this.ring[index] = undefined;
      }
      this.ring[this.total++ % capacity] = frame;
      this.bytes += frame.data.length;
    }
  }

  frames(limit = capacity) {
    const start = Math.max(this.dropped, this.total - limit);
    return Array.from({ length: this.total - start }, (_, i) => this.ring[(start + i) % capacity]!);
  }

  snapshot() {
    return { count: this.total - this.dropped, dropped: this.dropped, recent: this.frames(200), frames: () => this.frames() };
  }
}
