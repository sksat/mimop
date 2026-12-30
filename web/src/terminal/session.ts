import { MAX_UART_PORTS } from "../boards";

const encoder = new TextEncoder();
type Writer = (chunk: Uint8Array | null) => void;

function empty(epoch: number) {
  return { epoch, hasOutput: false, hasUnread: false, unreadLines: 0 };
}

export class TerminalPort {
  readonly limit: number;
  private buffer: Uint8Array;
  private end = 0;
  private generation = 0;
  revision = () => this.generation;
  private writers = new Set<Writer>();
  private listeners = new Set<() => void>();
  private summary = empty(0);
  private following = true;
  private unread = 0;
  private timer?: ReturnType<typeof setTimeout>;
  private cut = false;
  get truncated() { return this.cut || this.end > this.limit; }
  get position() { return this.end; }

  constructor(limit = 100_000) {
    if (!Number.isSafeInteger(limit) || limit < 1) throw new RangeError("Invalid terminal limit");
    this.limit = limit;
    this.buffer = new Uint8Array(limit);
  }

  snapshot = () => this.summary;

  observe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  subscribe(writer: Writer) {
    this.writers.add(writer);
    return () => { this.writers.delete(writer); };
  }

  private publish(summary: ReturnType<typeof empty>) {
    clearTimeout(this.timer);
    this.timer = undefined;
    this.summary = summary;
    for (const notify of this.listeners) notify();
  }

  reset(epoch: number) {
    this.generation++;
    this.cut = false;
    this.end = this.unread = 0;
    this.following = true;
    for (const write of this.writers) write(null);
    this.publish(empty(epoch));
  }

  restore(tail: import("../session/transport").TerminalTail) {
    this.cut = tail.truncated;
    this.append(tail.data);
  }

  follow(value: boolean) {
    this.following = value;
    if (value && this.summary.hasUnread) {
      this.unread = 0;
      this.publish({ ...this.summary, hasUnread: false, unreadLines: 0 });
    }
  }

  bytes(from = 0, max = this.limit) {
    const start = Math.max(from, this.end - this.limit);
    const result = new Uint8Array(Math.min(max, this.end - start));
    const index = start % this.limit;
    const first = Math.min(result.length, this.limit - index);
    result.set(this.buffer.subarray(index, index + first));
    result.set(this.buffer.subarray(0, result.length - first), first);
    return result;
  }

  text() {
    return new TextDecoder().decode(this.bytes());
  }

  append(data: string | Uint8Array) {
    if (!data.length) return;
    const chunk = typeof data === "string" ? encoder.encode(data) : data;
    this.end += chunk.length;
    const tail = chunk.subarray(-this.limit);
    const index = (this.end - tail.length) % this.limit;
    const first = Math.min(tail.length, this.limit - index);
    this.buffer.set(tail.subarray(0, first), index);
    this.buffer.set(tail.subarray(first));
    for (const write of this.writers) write(chunk);
    if (!this.following) {
      for (const byte of chunk) if (byte === 10) this.unread++;
    }
    if (!this.summary.hasOutput || (!this.following && !this.summary.hasUnread)) {
      this.publish({ ...this.summary, hasOutput: true, hasUnread: !this.following, unreadLines: this.unread });
    } else if (this.unread !== this.summary.unreadLines && this.timer === undefined) {
      this.timer = setTimeout(() => this.publish({ ...this.summary, unreadLines: this.unread }), 100);
    }
  }
}

export class TerminalSession {
  readonly uart = Array.from({ length: MAX_UART_PORTS }, () => new TerminalPort());
  readonly usb = new TerminalPort();
  readonly rtt = new TerminalPort();
  readonly defmt = new TerminalPort();

  reset(epoch: number) {
    for (const port of [...this.uart, this.usb, this.rtt, this.defmt]) port.reset(epoch);
  }
}
