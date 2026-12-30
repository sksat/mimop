import { expect, it, vi } from "vitest";
import { TerminalPort } from "./session";

it("retains only the tail while subscribers receive entire chunks", () => {
  const port = new TerminalPort(5);
  const write = vi.fn();
  const unsubscribe = port.subscribe(write);
  port.append("abc");
  port.append("def");
  expect(port.text()).toBe("bcdef");
  port.append("123456");
  expect(port.text()).toBe("23456");
  unsubscribe();
  port.reset(1);
  expect(write.mock.calls).toEqual(["abc", "def", "123456"].map(text => [new TextEncoder().encode(text)]));
  expect(port.text()).toBe("");
  expect(port.snapshot().hasOutput).toBe(false);
});

it("publishes the first byte once and batches unread counts", () => {
  vi.useFakeTimers();
  try {
    const port = new TerminalPort();
    const notify = vi.fn();
    port.observe(notify);
    port.append("");
    expect(notify).not.toHaveBeenCalled();
    port.append("a");
    port.append("b");
    expect(notify).toHaveBeenCalledTimes(1);
    port.follow(false);
    for (let i = 0; i < 100; i++) port.append("c\n");
    expect(notify).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(100);
    expect(port.snapshot().unreadLines).toBe(100);
    expect(notify).toHaveBeenCalledTimes(3);
  } finally {
    vi.useRealTimers();
  }
});

it("replays the retained bytes exactly, even across split UTF-8 and a ring wrap", () => {
  const port = new TerminalPort(6);
  port.append(Uint8Array.of(42, 0, 255, 128, 227));
  port.append(Uint8Array.of(129, 130));
  expect(port.bytes()).toEqual(Uint8Array.of(0, 255, 128, 227, 129, 130));
  expect(port.text()).toBe("\0��あ");
  expect(port.truncated).toBe(true);
  port.reset(7);
  expect(port.snapshot().epoch).toBe(7);
  expect(port.bytes()).toHaveLength(0);
});
