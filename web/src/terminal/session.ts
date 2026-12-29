import { MAX_UART_PORTS } from "../boards";

export type TerminalChunk = string;
type Writer = (chunk: TerminalChunk | null) => void;

function empty(epoch: number) {
  return { epoch, hasOutput: false, hasUnread: false, unreadLines: 0 };
}

export class TerminalPort {
  readonly limit: number;
  private chunks: TerminalChunk[] = [];
  private head = 0;
  private length = 0;
  private writers = new Set<Writer>();
  private listeners = new Set<() => void>();
  private summary = empty(0);
  private following = true;
  private unread = 0;
  private timer?: ReturnType<typeof setTimeout>;
  truncated = false;

  constructor(limit = 100_000) {
    if (!Number.isSafeInteger(limit) || limit < 1) throw new RangeError("Invalid terminal limit");
    this.limit = limit;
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
    this.chunks = [];
    this.head = this.length = this.unread = 0;
    this.truncated = false;
    this.following = true;
    for (const write of this.writers) write(null);
    this.publish(empty(epoch));
  }

  follow(value: boolean) {
    this.following = value;
    if (value && this.summary.hasUnread) {
      this.unread = 0;
      this.publish({ ...this.summary, hasUnread: false, unreadLines: 0 });
    }
  }

  text() {
    return this.chunks.slice(this.head).join("");
  }

  append(chunk: TerminalChunk) {
    if (!chunk.length) return;
    this.chunks.push(chunk);
    this.length += chunk.length;
    if (this.length > this.limit) {
      this.truncated = true;
      while (this.length - this.chunks[this.head].length >= this.limit) {
        this.length -= this.chunks[this.head].length;
        this.chunks[this.head++] = "";
      }
      this.chunks[this.head] = this.chunks[this.head].slice(this.length - this.limit);
      this.length = this.limit;
      // Amortize eviction without retaining large discarded strings.
      if (this.head >= 256 || this.head * 2 >= this.chunks.length) {
        this.chunks = this.chunks.slice(this.head);
        this.head = 0;
      }
    }
    for (const write of this.writers) write(chunk);
    if (!this.following) this.unread += chunk.match(/\n/g)?.length ?? 0;
    if (!this.summary.hasOutput || (!this.following && !this.summary.hasUnread)) {
      this.publish({ ...this.summary, hasOutput: true, hasUnread: !this.following, unreadLines: this.unread });
    } else if (this.unread !== this.summary.unreadLines && this.timer === undefined) {
      this.timer = setTimeout(() => this.publish({ ...this.summary, unreadLines: this.unread }), 100);
    }
  }
}

export class TerminalSession {
  readonly uart = Array.from({ length: MAX_UART_PORTS }, () => new TerminalPort());
  readonly rtt = new TerminalPort();
  readonly defmt = new TerminalPort();

  reset(epoch: number) {
    for (const port of [...this.uart, this.rtt, this.defmt]) port.reset(epoch);
  }
}
