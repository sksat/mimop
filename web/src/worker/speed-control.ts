import type { SpeedTarget } from "../session/protocol";

const MIN_BATCH = 1_000;
const MAX_BATCH = 10_000_000;
const MIN_BATCH_UNLIMITED = 10_000;
const TARGET_WALL_MS = 16;
// How far behind schedule a paced run may be and still catch up.
const MAX_CATCH_UP_MS = 100;
// Unlimited mode uses longer batches to minimize setTimeout(0) overhead (~4ms)
const TARGET_WALL_MS_UNLIMITED = 50;

interface ComputeNextBatchParams {
  wallElapsedMs: number;
  ticksExecuted: number;
  sysClkHz: number;
  targetSpeed: SpeedTarget;
  currentBatchSize: number;
  /** How late this slice started, as Pacer measures it. */
  lateMs?: number;
}

interface ComputeNextBatchResult {
  batchSize: number;
  sleepMs: number;
}

export function computeNextBatch({
  wallElapsedMs,
  ticksExecuted,
  sysClkHz,
  targetSpeed,
  currentBatchSize,
  lateMs = 0,
}: ComputeNextBatchParams): ComputeNextBatchResult {
  if (targetSpeed === "unlimited") {
    // Use adaptive batch based on actual execution speed when data available,
    // otherwise grow by 1.5x to ramp up quickly
    let newBatch: number;
    if (wallElapsedMs > 0 && ticksExecuted > 0) {
      const stepsPerMs = ticksExecuted / wallElapsedMs;
      newBatch = Math.round(stepsPerMs * TARGET_WALL_MS_UNLIMITED);
    } else {
      newBatch = Math.round(currentBatchSize * 1.5);
    }
    const batchSize = clamp(newBatch, MIN_BATCH_UNLIMITED, MAX_BATCH);
    return { batchSize, sleepMs: 0 };
  }

  // Guarded: no useful data to adapt from
  if (wallElapsedMs <= 0 || ticksExecuted <= 0) {
    return { batchSize: currentBatchSize, sleepMs: 0 };
  }

  const targetWallMs = (ticksExecuted / sysClkHz / targetSpeed) * 1000;
  const sleepMs = Math.max(0, targetWallMs - wallElapsedMs - lateMs);

  // A sleeping CPU runs far faster than real time, so execution time alone
  // would let one slice cover seconds in which no input or output passes.
  const stepsPerMs = ticksExecuted / wallElapsedMs;
  const paced = (sysClkHz * targetSpeed) / 1000;
  const batchSize = clamp(
    Math.round(Math.min(stepsPerMs, paced) * TARGET_WALL_MS),
    MIN_BATCH,
    MAX_BATCH,
  );

  return { batchSize, sleepMs };
}

/** Keeps the average speed when timers fire late. */
export class Pacer {
  private due?: number;

  reset() {
    this.due = undefined;
  }

  next(startMs: number, endMs: number, params: Omit<ComputeNextBatchParams, "wallElapsedMs" | "lateMs">): ComputeNextBatchResult {
    const lateMs = clamp(startMs - (this.due ?? startMs), 0, MAX_CATCH_UP_MS);
    const { ticksExecuted, sysClkHz, targetSpeed } = params;
    this.due = targetSpeed === "unlimited"
      ? undefined
      : startMs - lateMs + (ticksExecuted / sysClkHz / targetSpeed) * 1000;
    return computeNextBatch({ ...params, wallElapsedMs: endMs - startMs, lateMs });
  }
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}
