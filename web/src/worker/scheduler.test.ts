import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import {
  createTimeoutScheduler,
  createMessageChannelScheduler,
} from "./scheduler";

describe("createTimeoutScheduler", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("calls callback after delay", () => {
    const cb = vi.fn();
    const scheduler = createTimeoutScheduler(100);
    scheduler.schedule(cb);

    expect(cb).not.toHaveBeenCalled();
    vi.advanceTimersByTime(100);
    expect(cb).toHaveBeenCalledOnce();
  });

  it("cancel prevents callback", () => {
    const cb = vi.fn();
    const scheduler = createTimeoutScheduler(100);
    scheduler.schedule(cb);
    scheduler.cancel();

    vi.advanceTimersByTime(200);
    expect(cb).not.toHaveBeenCalled();
  });

  it("schedule with zero delay", () => {
    const cb = vi.fn();
    const scheduler = createTimeoutScheduler(0);
    scheduler.schedule(cb);

    vi.advanceTimersByTime(0);
    expect(cb).toHaveBeenCalledOnce();
  });

  it("reschedule cancels previous callback (single-flight)", () => {
    const first = vi.fn();
    const second = vi.fn();
    const scheduler = createTimeoutScheduler(100);
    scheduler.schedule(first);
    scheduler.schedule(second);

    vi.advanceTimersByTime(200);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledOnce();
  });
});

describe("createMessageChannelScheduler", () => {
  it("calls callback via message channel", async () => {
    const cb = vi.fn();
    const scheduler = createMessageChannelScheduler();
    scheduler.schedule(cb);

    // MessageChannel delivers asynchronously via macrotask.
    // setTimeout(0) may resolve before the message arrives on CI,
    // so retry a few times with increasing delay.
    for (let i = 0; i < 10; i++) {
      await new Promise((resolve) => setTimeout(resolve, 5));
      if (cb.mock.calls.length > 0) break;
    }
    expect(cb).toHaveBeenCalledOnce();
  });

  it("cancel prevents callback from firing", async () => {
    const cb = vi.fn();
    const scheduler = createMessageChannelScheduler();
    scheduler.schedule(cb);
    scheduler.cancel();

    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(cb).not.toHaveBeenCalled();
  });

  it("cancel after message queued still prevents callback", async () => {
    // Simulates pause → stale message scenario
    const cb = vi.fn();
    const scheduler = createMessageChannelScheduler();
    scheduler.schedule(cb);
    // Cancel immediately (message already queued in port)
    scheduler.cancel();

    // Even when the port1.onmessage fires, cb should not be called
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(cb).not.toHaveBeenCalled();
  });

  it("schedule after cancel works correctly", async () => {
    // Simulates pause → run sequence
    const staleCallback = vi.fn();
    const freshCallback = vi.fn();
    const scheduler = createMessageChannelScheduler();

    // Schedule and cancel (simulates pause)
    scheduler.schedule(staleCallback);
    scheduler.cancel();

    // Schedule new callback (simulates run)
    scheduler.schedule(freshCallback);

    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(staleCallback).not.toHaveBeenCalled();
    expect(freshCallback).toHaveBeenCalledOnce();
  });
});
