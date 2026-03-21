/**
 * Single-flight scheduler abstraction for the emulator run loop.
 *
 * Contract: at most one outstanding callback at a time. Calling schedule()
 * while a previous callback is pending replaces it. cancel() invalidates
 * any pending callback. Multiple concurrent schedule() calls are undefined.
 */
export interface Scheduler {
  schedule(callback: () => void): void;
  cancel(): void;
}

/** setTimeout-based scheduler (used for paced modes and non-zero delays). */
export function createTimeoutScheduler(delayMs: number): Scheduler {
  let id: ReturnType<typeof setTimeout> | null = null;
  return {
    schedule(cb) {
      if (id !== null) {
        clearTimeout(id);
      }
      id = setTimeout(cb, delayMs);
    },
    cancel() {
      if (id !== null) {
        clearTimeout(id);
        id = null;
      }
    },
  };
}

/**
 * MessageChannel-based zero-delay scheduler (unlimited mode).
 *
 * Bypasses the browser's ~4ms setTimeout(0) clamp by using
 * MessageChannel.port2.postMessage(null) for scheduling.
 * cancel() sets pending to null; if the queued message still fires,
 * onmessage is a no-op. The worker's `running` guard provides a
 * second layer of defense against stale callbacks.
 */
export function createMessageChannelScheduler(): Scheduler {
  const channel = new MessageChannel();
  let pending: (() => void) | null = null;
  let generation = 0;
  channel.port1.onmessage = (e: MessageEvent<number>) => {
    // Ignore stale messages from before cancel/reschedule
    if (e.data !== generation) return;
    const cb = pending;
    pending = null;
    cb?.();
  };
  return {
    schedule(cb) {
      generation++;
      pending = cb;
      channel.port2.postMessage(generation);
    },
    cancel() {
      generation++;
      pending = null;
    },
  };
}
