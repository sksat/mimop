import { vi } from "vitest";
import { workerAccess, type SessionEvent, type Transport, type SessionStatus } from "./transport";

export class FakeTransport implements Transport {
  status: SessionStatus = workerAccess;
  send = vi.fn<Transport["send"]>();
  close = vi.fn();
  emit: (event: SessionEvent) => void = () => {};
  update: (status: SessionStatus) => void = () => {};
  subscribe(emit: typeof this.emit, change: typeof this.update) {
    this.emit = emit;
    this.update = status => { this.status = status; change(status); };
    return () => { this.emit = () => {}; this.update = () => {}; };
  }
}
