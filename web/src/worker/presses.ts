import type { BoardInputAction } from "../session/protocol";

/**
 * A click lasts some wall-clock time. On a run slower than real time that is much
 * shorter in virtual time, and firmware that polls its buttons would never see it.
 */
export const MIN_PRESS_SECONDS = 0.05;

/** Keeps each level of a momentary control for MIN_PRESS_SECONDS of virtual time. */
export function createPressQueue(apply: (action: BoardInputAction) => void, minTicks: () => number) {
  const controls = new Map<string, { until: number; waiting: BoardInputAction[] }>();
  return {
    push(control: string, action: BoardInputAction, now: number) {
      const held = controls.get(control);
      if (held && (held.waiting.length > 0 || now < held.until)) {
        held.waiting.push(action);
        return;
      }
      controls.set(control, { until: now + minTicks(), waiting: [] });
      apply(action);
    },
    poll(now: number) {
      for (const [control, held] of controls) {
        if (now < held.until) continue;
        const next = held.waiting.shift();
        if (next) {
          held.until = now + minTicks();
          apply(next);
        } else controls.delete(control);
      }
    },
    /** Applies everything that waits: without virtual time passing, nothing else would. */
    flush() {
      for (const { waiting } of controls.values()) for (const action of waiting) apply(action);
      controls.clear();
    },
    clear() {
      controls.clear();
    },
  };
}
