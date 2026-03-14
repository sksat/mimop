import type { SpeedTarget } from "./protocol";

const MIN_BATCH = 1_000;
const MAX_BATCH = 10_000_000;
const MIN_BATCH_UNLIMITED = 10_000;
const TARGET_WALL_MS = 16;
// Unlimited mode uses longer batches to minimize setTimeout(0) overhead (~4ms)
const TARGET_WALL_MS_UNLIMITED = 50;

interface ComputeNextBatchParams {
  wallElapsedMs: number;
  ticksExecuted: number;
  sysClkHz: number;
  targetSpeed: SpeedTarget;
  currentBatchSize: number;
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

  const virtualSec = ticksExecuted / sysClkHz;
  const targetWallMs = (virtualSec / targetSpeed) * 1000;
  const sleepMs = Math.max(0, targetWallMs - wallElapsedMs);

  // Adaptive batch: target ~16ms of wall-clock execution time
  const stepsPerMs = ticksExecuted / wallElapsedMs;
  const batchSize = clamp(
    Math.round(stepsPerMs * TARGET_WALL_MS),
    MIN_BATCH,
    MAX_BATCH,
  );

  return { batchSize, sleepMs };
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}
