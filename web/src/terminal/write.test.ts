import { expect, it, vi } from "vitest";
import { TerminalPort } from "./session";
import { connectOutput } from "./write";

it("batches frames, bounds stalled writes and replays the retained tail on remount", () => {
  vi.useFakeTimers();
  try {
    const port = new TerminalPort(5);
    const write = vi.fn<(data: Uint8Array, done: () => void) => void>();
    const reset = vi.fn();
    const off = connectOutput(port, { write, reset });
    port.append("a");
    port.append("b");
    vi.advanceTimersToNextFrame();
    expect(Array.from(write.mock.calls[0][0])).toEqual([97, 98]);
    for (let i = 0; i < 20; i++) {
      port.append("overflow");
      vi.advanceTimersToNextFrame();
    }
    expect(write).toHaveBeenCalledTimes(1);
    write.mock.calls[0][1]();
    vi.advanceTimersToNextFrame();
    expect(new TextDecoder().decode(write.mock.calls[1][0])).toBe("rflow");
    port.reset(1);
    port.append("fresh");
    write.mock.calls[1][1]();
    vi.advanceTimersToNextFrame();
    expect(reset).toHaveBeenCalled();
    expect(new TextDecoder().decode(write.mock.calls[2][0])).toBe("fresh");
    off();
    const stop = connectOutput(port, { write, reset });
    vi.advanceTimersToNextFrame();
    expect(new TextDecoder().decode(write.mock.calls[3][0])).toBe("fresh");
    stop();
  } finally {
    vi.useRealTimers();
  }
});

it("limits the parser to 8 KiB while a producer outruns it", () => {
  vi.useFakeTimers();
  try {
    const port = new TerminalPort();
    const write = vi.fn<(data: Uint8Array, done: () => void) => void>();
    const stop = connectOutput(port, { write, reset: vi.fn() });
    const burst = new Uint8Array(65536);
    for (let i = 0; i < 256; i++) {
      burst.fill(i);
      port.append(burst);
      vi.advanceTimersToNextFrame();
    }
    expect(write).toHaveBeenCalledTimes(1);
    expect(write.mock.calls[0][0]).toHaveLength(8192);
    expect(port.bytes()).toHaveLength(port.limit);
    expect(port.bytes().at(-1)).toBe(255);
    stop();
    write.mock.calls[0][1]();
    vi.advanceTimersToNextFrame();
    expect(write).toHaveBeenCalledTimes(1);
  } finally {
    vi.useRealTimers();
  }
});
